use std::collections::{BTreeMap, BTreeSet, HashMap};

use rspirv::dr::{Block, Function, Instruction, Operand};
use rspirv::spirv::{Decoration, MemoryAccess, MemorySemantics, Op, Scope, StorageClass, Word};

use crate::access::{Binding, BindingAccess, BindingClass};
use crate::cooperative;
use crate::error::{Error, Result};
use crate::reflect::ShaderStage;
use crate::rewrite::{
    ConstantIndex, DecorationIndex, EditModule, TypeIndex, TypeNode, emit_address_spec_constant,
    inst, prepare_physical_module, resolve_instrument_spec_id,
};

pub const HEADER_BYTES: u32 = 16;
pub const RECORD_BYTES: u32 = 32;
pub const RECORD_WORDS: u32 = RECORD_BYTES / 4;
pub const MAX_CAPACITY: u32 = 1 << 16;

pub(crate) const KIND_BINDING: u32 = 1;
const KIND_ADDRESS: u32 = 2;
pub(crate) const KIND_HEAP: u32 = 3;
const ACCESS_READ: u32 = 1;
const ACCESS_WRITE: u32 = 2;
const UNKNOWN_ELEMENT: u32 = u32::MAX;
const TYPE_DEPTH_LIMIT: u32 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BindingElementAccess {
    pub binding: Binding,
    pub element: u32,
    pub access: BindingAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeapElementAccess {
    pub index: u32,
    pub access: BindingAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AddressAccess {
    pub address: u64,
    pub size: u64,
    pub access: BindingAccess,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageAccess {
    pub stage: ShaderStage,
    pub bindings: Vec<BindingElementAccess>,
    pub heaps: Vec<HeapElementAccess>,
    pub addresses: Vec<AddressAccess>,
    pub unresolved: bool,
    pub truncated: bool,
}

impl StageAccess {
    pub fn binding_access(&self, binding: Binding, element: u32) -> Option<BindingAccess> {
        self.bindings
            .iter()
            .find(|entry| entry.binding == binding && entry.element == element)
            .map(|entry| entry.access)
    }

    pub fn binding_elements(&self, binding: Binding) -> Vec<u32> {
        let mut elements: Vec<u32> = self
            .bindings
            .iter()
            .filter(|entry| entry.binding == binding)
            .map(|entry| entry.element)
            .collect();
        elements.sort_unstable();
        elements.dedup();
        elements
    }

    pub fn complete(&self) -> bool {
        !self.unresolved && !self.truncated
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DynamicAccess {
    pub stages: Vec<StageAccess>,
    pub total: u32,
    pub truncated: bool,
}

impl DynamicAccess {
    pub fn stage(&self, stage: ShaderStage) -> Option<&StageAccess> {
        self.stages.iter().find(|entry| entry.stage == stage)
    }

    pub fn complete(&self) -> bool {
        !self.truncated && self.stages.iter().all(StageAccess::complete)
    }
}

#[derive(Clone, Debug)]
pub struct Instrumented {
    pub spirv: Vec<Word>,
    pub spec_id: u32,
    pub capacity: u32,
    pub sites: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ElementRef {
    Scalar,
    Literal(u32),
    Value(Word),
    Unknown,
}

impl ElementRef {
    fn stabilized(self) -> Self {
        match self {
            Self::Value(_) => Self::Unknown,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Origin {
    variable: Word,
    element: ElementRef,
    pointer: bool,
}

#[derive(Clone, Copy)]
struct DescriptorVar {
    binding: Binding,
    is_array: bool,
    is_image: bool,
}

#[derive(Clone, Copy, Debug)]
enum Emission {
    Binding {
        class: BindingClass,
        space: u32,
        binding: u32,
        element: u32,
        access: BindingAccess,
    },
    BindingValue {
        class: BindingClass,
        space: u32,
        binding: u32,
        element: Word,
        access: BindingAccess,
    },
    Address {
        pointer: Word,
        size: u64,
        access: BindingAccess,
    },
}

pub(crate) fn stage_code(stage: ShaderStage) -> u32 {
    match stage {
        ShaderStage::Vertex => 1,
        ShaderStage::TessellationControl => 2,
        ShaderStage::TessellationEvaluation => 3,
        ShaderStage::Geometry => 4,
        ShaderStage::Fragment => 5,
        ShaderStage::Compute => 6,
        ShaderStage::Task => 7,
        ShaderStage::Mesh => 8,
        ShaderStage::RayGeneration => 9,
        ShaderStage::Intersection => 10,
        ShaderStage::AnyHit => 11,
        ShaderStage::ClosestHit => 12,
        ShaderStage::Miss => 13,
        ShaderStage::Callable => 14,
        ShaderStage::Object => 15,
        ShaderStage::Tile => 16,
        ShaderStage::Node => 17,
    }
}

fn stage_from_code(code: u32) -> Option<ShaderStage> {
    Some(match code {
        1 => ShaderStage::Vertex,
        2 => ShaderStage::TessellationControl,
        3 => ShaderStage::TessellationEvaluation,
        4 => ShaderStage::Geometry,
        5 => ShaderStage::Fragment,
        6 => ShaderStage::Compute,
        7 => ShaderStage::Task,
        8 => ShaderStage::Mesh,
        9 => ShaderStage::RayGeneration,
        10 => ShaderStage::Intersection,
        11 => ShaderStage::AnyHit,
        12 => ShaderStage::ClosestHit,
        13 => ShaderStage::Miss,
        14 => ShaderStage::Callable,
        15 => ShaderStage::Object,
        16 => ShaderStage::Tile,
        17 => ShaderStage::Node,
        _ => return None,
    })
}

pub(crate) fn class_code(class: BindingClass) -> u32 {
    match class {
        BindingClass::ConstantBuffer => 1,
        BindingClass::ShaderResource => 2,
        BindingClass::UnorderedAccess => 3,
        BindingClass::Buffer => 4,
        BindingClass::Texture => 5,
    }
}

fn class_from_code(code: u32) -> Option<BindingClass> {
    Some(match code {
        1 => BindingClass::ConstantBuffer,
        2 => BindingClass::ShaderResource,
        3 => BindingClass::UnorderedAccess,
        4 => BindingClass::Buffer,
        5 => BindingClass::Texture,
        _ => return None,
    })
}

pub(crate) fn access_flags(access: BindingAccess) -> u32 {
    (u32::from(access.read) * ACCESS_READ) | (u32::from(access.write) * ACCESS_WRITE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndexValue {
    Uint32,
    Int32,
    Uint64,
    Int64,
    Unsupported,
}

fn index_value_kind(types: &TypeIndex, value_types: &HashMap<Word, Word>, id: Word) -> IndexValue {
    let Some(type_id) = value_types.get(&id) else {
        return IndexValue::Unsupported;
    };
    match types.node(*type_id) {
        Some(TypeNode::Int {
            width: 32,
            signed: false,
        }) => IndexValue::Uint32,
        Some(TypeNode::Int {
            width: 32,
            signed: true,
        }) => IndexValue::Int32,
        Some(TypeNode::Int {
            width: 64,
            signed: false,
        }) => IndexValue::Uint64,
        Some(TypeNode::Int {
            width: 64,
            signed: true,
        }) => IndexValue::Int64,
        _ => IndexValue::Unsupported,
    }
}

fn collect_value_types(module: &rspirv::dr::Module) -> HashMap<Word, Word> {
    let mut types = HashMap::new();
    let mut collect = |instruction: &Instruction| {
        if let (Some(result_type), Some(result_id)) =
            (instruction.result_type, instruction.result_id)
        {
            types.insert(result_id, result_type);
        }
    };
    for instruction in &module.types_global_values {
        collect(instruction);
    }
    for function in &module.functions {
        for parameter in &function.parameters {
            collect(parameter);
        }
        for block in &function.blocks {
            for instruction in &block.instructions {
                collect(instruction);
            }
        }
    }
    types
}

fn descriptor_variables(
    types: &TypeIndex,
    decorations: &DecorationIndex,
) -> HashMap<Word, DescriptorVar> {
    let mut descriptors = HashMap::new();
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
        let Some(storage) = types.variable_storage(variable) else {
            continue;
        };
        let pointee = types.variable_pointee(variable);
        let Some(class) = crate::access::classify_variable(types, decorations, storage, pointee)
        else {
            continue;
        };
        let pointee = pointee.unwrap_or(0);
        let is_array = matches!(
            types.node(pointee),
            Some(TypeNode::Array { .. } | TypeNode::RuntimeArray { .. })
        );
        let is_image = crate::access::peel_array(types, pointee).is_some_and(|ty| {
            matches!(
                types.node(ty),
                Some(
                    TypeNode::Image { .. }
                        | TypeNode::SampledImage { .. }
                        | TypeNode::Sampler
                        | TypeNode::AccelerationStructure
                )
            )
        });
        descriptors.insert(
            variable,
            DescriptorVar {
                binding: Binding::new(class, space, binding),
                is_array,
                is_image,
            },
        );
    }
    descriptors
}

fn add_origins(
    origins: &mut HashMap<Word, BTreeSet<Origin>>,
    id: Word,
    incoming: impl IntoIterator<Item = Origin>,
) -> bool {
    let entry = origins.entry(id).or_default();
    let before = entry.len();
    entry.extend(incoming);
    entry.len() != before
}

fn origins_of(origins: &HashMap<Word, BTreeSet<Origin>>, id: Word) -> Vec<Origin> {
    origins
        .get(&id)
        .map(|entries| entries.iter().copied().collect())
        .unwrap_or_default()
}

fn stabilized_origins(origins: &HashMap<Word, BTreeSet<Origin>>, id: Word) -> Vec<Origin> {
    origins_of(origins, id)
        .into_iter()
        .map(|origin| Origin {
            element: origin.element.stabilized(),
            ..origin
        })
        .collect()
}

fn index_operand(
    operand: Option<&Operand>,
    constants: &ConstantIndex,
    values: &HashMap<Word, Word>,
    types: &TypeIndex,
) -> Option<ElementRef> {
    let Some(Operand::IdRef(index)) = operand else {
        return None;
    };
    if let Some(value) = constants.u32(*index) {
        return Some(ElementRef::Literal(value));
    }
    match index_value_kind(types, values, *index) {
        IndexValue::Unsupported => None,
        _ => Some(ElementRef::Value(*index)),
    }
}

fn propagation_opcode(opcode: Op) -> bool {
    cooperative::is_load(opcode)
        || matches!(
            opcode,
            Op::AccessChain
                | Op::InBoundsAccessChain
                | Op::PtrAccessChain
                | Op::InBoundsPtrAccessChain
                | Op::UntypedAccessChainKHR
                | Op::UntypedInBoundsAccessChainKHR
                | Op::UntypedPtrAccessChainKHR
                | Op::UntypedInBoundsPtrAccessChainKHR
                | Op::CopyObject
                | Op::Bitcast
                | Op::Load
                | Op::Phi
                | Op::Select
                | Op::SampledImage
                | Op::Image
                | Op::FunctionCall
                | Op::ReturnValue
                | Op::BufferPointerEXT
                | Op::ImageTexelPointer
                | Op::UntypedImageTexelPointerEXT
                | Op::RawAccessChainNV
                | Op::CompositeConstructReplicateEXT
        )
}

fn compute_origins(
    module: &rspirv::dr::Module,
    types: &TypeIndex,
    descriptors: &HashMap<Word, DescriptorVar>,
    constants: &ConstantIndex,
    values: &HashMap<Word, Word>,
    raw: &crate::raw::RawIndex,
) -> HashMap<Word, BTreeSet<Origin>> {
    let mut origins: HashMap<Word, BTreeSet<Origin>> = HashMap::new();
    for (&variable, descriptor) in descriptors {
        origins.insert(
            variable,
            BTreeSet::from([Origin {
                variable,
                element: if descriptor.is_array {
                    ElementRef::Unknown
                } else {
                    ElementRef::Scalar
                },
                pointer: true,
            }]),
        );
    }
    let mut function_params: HashMap<Word, Vec<Word>> = HashMap::new();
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
    let mut returns: HashMap<Word, BTreeSet<Origin>> = HashMap::new();
    for _ in 0..128 {
        let mut changed = false;
        for function in &module.functions {
            let function_id = function
                .def
                .as_ref()
                .and_then(|definition| definition.result_id)
                .unwrap_or(0);
            for block in &function.blocks {
                for instruction in &block.instructions {
                    let opcode = instruction.class.opcode;
                    let raw_instruction = (opcode == Op::Undef)
                        .then(|| instruction.result_id.and_then(|id| raw.instruction(id)))
                        .flatten();
                    if !propagation_opcode(opcode) && raw_instruction.is_none() {
                        continue;
                    }
                    if let Some(raw_instruction) = raw_instruction {
                        let incoming: Vec<Origin> = raw_instruction
                            .words
                            .iter()
                            .skip(3)
                            .flat_map(|id| origins_of(&origins, *id))
                            .map(|origin| Origin {
                                pointer: false,
                                ..origin
                            })
                            .collect();
                        if let Some(result_id) = instruction.result_id {
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        continue;
                    }
                    let Some(result_id) = instruction.result_id else {
                        if opcode == Op::ReturnValue
                            && let Some(value) = instruction.operands.first().and_then(id_ref)
                        {
                            let incoming = stabilized_origins(&origins, value);
                            changed |= add_origins(&mut returns, function_id, incoming);
                        }
                        continue;
                    };
                    match opcode {
                        Op::AccessChain
                        | Op::InBoundsAccessChain
                        | Op::PtrAccessChain
                        | Op::InBoundsPtrAccessChain
                        | Op::UntypedAccessChainKHR
                        | Op::UntypedInBoundsAccessChainKHR
                        | Op::UntypedPtrAccessChainKHR
                        | Op::UntypedInBoundsPtrAccessChainKHR => {
                            let untyped = matches!(
                                opcode,
                                Op::UntypedAccessChainKHR
                                    | Op::UntypedInBoundsAccessChainKHR
                                    | Op::UntypedPtrAccessChainKHR
                                    | Op::UntypedInBoundsPtrAccessChainKHR
                            );
                            let base_index = usize::from(untyped);
                            let Some(base) = instruction.operands.get(base_index).and_then(id_ref)
                            else {
                                continue;
                            };
                            let index = index_operand(
                                instruction.operands.get(base_index + 1),
                                constants,
                                values,
                                types,
                            );
                            let incoming: Vec<Origin> = origins_of(&origins, base)
                                .into_iter()
                                .map(|mut origin| {
                                    if base == origin.variable
                                        && descriptors
                                            .get(&origin.variable)
                                            .is_some_and(|descriptor| descriptor.is_array)
                                        && let Some(index) = index
                                    {
                                        origin.element = index;
                                    }
                                    origin
                                })
                                .collect();
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        Op::CopyObject
                        | Op::Bitcast
                        | Op::BufferPointerEXT
                        | Op::RawAccessChainNV
                        | Op::CompositeConstructReplicateEXT => {
                            let Some(source) = instruction.operands.first().and_then(id_ref) else {
                                continue;
                            };
                            let incoming = origins_of(&origins, source);
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        Op::Phi => {
                            let incoming: Vec<Origin> = instruction
                                .operands
                                .iter()
                                .step_by(2)
                                .filter_map(id_ref)
                                .flat_map(|id| stabilized_origins(&origins, id))
                                .collect();
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        Op::Select => {
                            let incoming: Vec<Origin> = instruction
                                .operands
                                .iter()
                                .skip(1)
                                .take(2)
                                .filter_map(id_ref)
                                .flat_map(|id| origins_of(&origins, id))
                                .collect();
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        Op::Load => {
                            let Some(pointer) = instruction.operands.first().and_then(id_ref)
                            else {
                                continue;
                            };
                            let incoming: Vec<Origin> = origins_of(&origins, pointer)
                                .into_iter()
                                .map(|origin| Origin {
                                    pointer: false,
                                    ..origin
                                })
                                .collect();
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        opcode if cooperative::is_load(opcode) => {
                            let Some(pointer) = instruction.operands.first().and_then(id_ref)
                            else {
                                continue;
                            };
                            let incoming: Vec<Origin> = origins_of(&origins, pointer)
                                .into_iter()
                                .map(|origin| Origin {
                                    pointer: false,
                                    ..origin
                                })
                                .collect();
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        Op::SampledImage | Op::Image => {
                            let Some(image) = instruction.operands.first().and_then(id_ref) else {
                                continue;
                            };
                            let incoming: Vec<Origin> = origins_of(&origins, image)
                                .into_iter()
                                .map(|origin| Origin {
                                    pointer: false,
                                    ..origin
                                })
                                .collect();
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        Op::ImageTexelPointer | Op::UntypedImageTexelPointerEXT => {
                            let image_index =
                                usize::from(opcode == Op::UntypedImageTexelPointerEXT) + 1;
                            let Some(image) =
                                instruction.operands.get(image_index).and_then(id_ref)
                            else {
                                continue;
                            };
                            let incoming: Vec<Origin> = origins_of(&origins, image)
                                .into_iter()
                                .map(|origin| Origin {
                                    pointer: true,
                                    ..origin
                                })
                                .collect();
                            changed |= add_origins(&mut origins, result_id, incoming);
                        }
                        Op::FunctionCall => {
                            let Some(function) = instruction.operands.first().and_then(id_ref)
                            else {
                                continue;
                            };
                            if let Some(returned) = returns.get(&function) {
                                let incoming: Vec<Origin> = returned
                                    .iter()
                                    .map(|origin| Origin {
                                        element: origin.element.stabilized(),
                                        ..*origin
                                    })
                                    .collect();
                                changed |= add_origins(&mut origins, result_id, incoming);
                            }
                            if let Some(params) = function_params.get(&function) {
                                for (index, parameter) in params.iter().enumerate() {
                                    let Some(argument) =
                                        instruction.operands.get(index + 1).and_then(id_ref)
                                    else {
                                        continue;
                                    };
                                    let incoming = stabilized_origins(&origins, argument);
                                    changed |= add_origins(&mut origins, *parameter, incoming);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    origins
}

fn id_ref(operand: &Operand) -> Option<Word> {
    match operand {
        Operand::IdRef(id) => Some(*id),
        _ => None,
    }
}

fn is_atomic_opcode(opcode: Op) -> bool {
    matches!(
        opcode,
        Op::AtomicLoad
            | Op::AtomicStore
            | Op::AtomicExchange
            | Op::AtomicCompareExchange
            | Op::AtomicCompareExchangeWeak
            | Op::AtomicIIncrement
            | Op::AtomicIDecrement
            | Op::AtomicIAdd
            | Op::AtomicISub
            | Op::AtomicSMin
            | Op::AtomicUMin
            | Op::AtomicSMax
            | Op::AtomicUMax
            | Op::AtomicAnd
            | Op::AtomicOr
            | Op::AtomicXor
            | Op::AtomicFlagTestAndSet
            | Op::AtomicFlagClear
            | Op::AtomicFAddEXT
            | Op::AtomicFMinEXT
            | Op::AtomicFMaxEXT
    )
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

fn is_image_read_opcode(opcode: Op) -> bool {
    matches!(
        opcode,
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
            | Op::ImageQuerySamples
    )
}

fn type_size(
    types: &TypeIndex,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    type_id: Word,
    depth: u32,
) -> Option<u64> {
    if depth >= TYPE_DEPTH_LIMIT {
        return None;
    }
    Some(match types.node(type_id)? {
        TypeNode::Bool => 4,
        TypeNode::Int { width, .. } | TypeNode::Float { width, .. } => {
            u64::from(*width).div_ceil(8)
        }
        TypeNode::Vector { component, count } => {
            type_size(types, decorations, constants, *component, depth + 1)?
                .checked_mul(u64::from(*count))?
        }
        TypeNode::Matrix { column, count } => {
            type_size(types, decorations, constants, *column, depth + 1)?
                .checked_mul(u64::from(*count))?
        }
        TypeNode::Array { element, length } => {
            let count = u64::from(constants.u32(*length)?);
            let stride = decorations
                .lit(type_id, Decoration::ArrayStride)
                .map(u64::from)
                .or_else(|| type_size(types, decorations, constants, *element, depth + 1))?;
            stride.checked_mul(count)?
        }
        TypeNode::RuntimeArray { .. } => return None,
        TypeNode::Struct { members } => {
            let mut end = 0u64;
            for (index, member) in members.iter().enumerate() {
                let offset = decorations
                    .member_lit(type_id, index as u32, Decoration::Offset)
                    .map(u64::from)
                    .unwrap_or(end);
                let size = type_size(types, decorations, constants, *member, depth + 1)?;
                end = end.max(offset.checked_add(size)?);
            }
            end
        }
        TypeNode::Pointer { .. } => 8,
        TypeNode::CooperativeVector { component, count } => {
            type_size(types, decorations, constants, *component, depth + 1)?
                .checked_mul(u64::from(*count))?
        }
        TypeNode::CooperativeMatrix {
            component,
            rows,
            columns,
            ..
        } => type_size(types, decorations, constants, *component, depth + 1)?
            .checked_mul(u64::from(*rows))?
            .checked_mul(u64::from(*columns))?,
        TypeNode::CooperativeVectorMatrix {
            component,
            rows,
            columns,
            ..
        } => {
            let bits = u64::from(cooperative::component_format(*component)?.bits);
            bits.checked_mul(u64::from(*rows))?
                .checked_mul(u64::from(*columns))?
                .div_ceil(8)
        }
        _ => return None,
    })
}

fn pointer_pointee(types: &TypeIndex, pointer_type: Word) -> Option<Word> {
    match types.node(pointer_type)? {
        TypeNode::Pointer { pointee, .. } => Some(*pointee),
        _ => None,
    }
}

fn physical_pointer_size(
    types: &TypeIndex,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    values: &HashMap<Word, Word>,
    pointer: Word,
) -> Option<(bool, u64)> {
    let pointer_type = *values.get(&pointer)?;
    let storage = types.pointer_storage(pointer_type)?;
    if storage != StorageClass::PhysicalStorageBuffer {
        return None;
    }
    let pointee = pointer_pointee(types, pointer_type);
    let size = pointee
        .and_then(|pointee| type_size(types, decorations, constants, pointee, 0))
        .unwrap_or(0);
    Some((true, size))
}

fn emit_binding_sites(
    emissions: &mut Vec<Emission>,
    origins: &HashMap<Word, BTreeSet<Origin>>,
    descriptors: &HashMap<Word, DescriptorVar>,
    operand: Option<Word>,
    pointer_only: bool,
    access: BindingAccess,
) {
    let Some(operand) = operand else {
        return;
    };
    let mut seen = BTreeSet::new();
    for origin in origins_of(origins, operand) {
        if pointer_only && !origin.pointer {
            continue;
        }
        let Some(descriptor) = descriptors.get(&origin.variable) else {
            continue;
        };
        let binding = descriptor.binding;
        let (element, is_value) = match origin.element {
            ElementRef::Scalar => (0, false),
            ElementRef::Literal(value) => (value, false),
            ElementRef::Value(id) => (id, true),
            ElementRef::Unknown => (UNKNOWN_ELEMENT, false),
        };
        let key = (binding, element, is_value);
        if !seen.insert(key) {
            continue;
        }
        if is_value {
            emissions.push(Emission::BindingValue {
                class: binding.class,
                space: binding.space,
                binding: binding.binding,
                element,
                access,
            });
        } else {
            emissions.push(Emission::Binding {
                class: binding.class,
                space: binding.space,
                binding: binding.binding,
                element,
                access,
            });
        }
    }
}

fn emit_address_site(
    emissions: &mut Vec<Emission>,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    values: &HashMap<Word, Word>,
    pointer: Option<Word>,
    access: BindingAccess,
) {
    let Some(pointer) = pointer else {
        return;
    };
    if let Some((_, size)) = physical_pointer_size(types, decorations, constants, values, pointer) {
        emissions.push(Emission::Address {
            pointer,
            size,
            access,
        });
    }
}

fn collect_sites(
    module: &rspirv::dr::Module,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    values: &HashMap<Word, Word>,
    descriptors: &HashMap<Word, DescriptorVar>,
    origins: &HashMap<Word, BTreeSet<Origin>>,
    raw: &crate::raw::RawIndex,
) -> HashMap<(usize, usize, usize), Vec<Emission>> {
    let mut sites = HashMap::new();
    for (function_index, function) in module.functions.iter().enumerate() {
        for (block_index, block) in function.blocks.iter().enumerate() {
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                let opcode = instruction.class.opcode;
                let mut emissions = Vec::new();
                if opcode == Op::Undef
                    && let Some(raw_instruction) = instruction
                        .result_id
                        .and_then(|result| raw.instruction(result))
                {
                    let (pointer_word, access) = match raw_instruction.opcode {
                        crate::raw::OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV => {
                            (3usize, BindingAccess::from_bools(true, false))
                        }
                        crate::raw::OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV => {
                            (1usize, BindingAccess::from_bools(false, true))
                        }
                        _ => (usize::MAX, BindingAccess::default()),
                    };
                    if pointer_word != usize::MAX {
                        let pointer = raw_instruction.words.get(pointer_word).copied();
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            pointer,
                            true,
                            access,
                        );
                        emit_address_site(
                            &mut emissions,
                            types,
                            decorations,
                            constants,
                            values,
                            pointer,
                            access,
                        );
                    }
                }
                let pointer_operand = instruction.operands.first().and_then(id_ref);
                match opcode {
                    Op::Store => {
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            pointer_operand,
                            true,
                            BindingAccess::from_bools(false, true),
                        );
                        emit_address_site(
                            &mut emissions,
                            types,
                            decorations,
                            constants,
                            values,
                            pointer_operand,
                            BindingAccess::from_bools(false, true),
                        );
                    }
                    Op::Load => {
                        let handle_only = pointer_operand
                            .and_then(|pointer| {
                                origins_of(origins, pointer)
                                    .into_iter()
                                    .find(|origin| origin.pointer)
                                    .and_then(|origin| descriptors.get(&origin.variable))
                                    .map(|descriptor| descriptor.is_image)
                            })
                            .unwrap_or(false);
                        if !handle_only {
                            emit_binding_sites(
                                &mut emissions,
                                origins,
                                descriptors,
                                pointer_operand,
                                true,
                                BindingAccess::from_bools(true, false),
                            );
                        }
                        emit_address_site(
                            &mut emissions,
                            types,
                            decorations,
                            constants,
                            values,
                            pointer_operand,
                            BindingAccess::from_bools(true, false),
                        );
                    }
                    Op::ImageWrite => {
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            pointer_operand,
                            false,
                            BindingAccess::from_bools(false, true),
                        );
                    }
                    opcode if is_image_read_opcode(opcode) => {
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            pointer_operand,
                            false,
                            BindingAccess::from_bools(true, false),
                        );
                    }
                    opcode if ray_tracing_acceleration_operand(opcode).is_some() => {
                        let index = ray_tracing_acceleration_operand(opcode).unwrap_or(0);
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            instruction.operands.get(index).and_then(id_ref),
                            false,
                            BindingAccess::from_bools(true, false),
                        );
                    }
                    Op::CopyMemory | Op::CopyMemorySized => {
                        let target = pointer_operand;
                        let source = instruction.operands.get(1).and_then(id_ref);
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            target,
                            true,
                            BindingAccess::from_bools(false, true),
                        );
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            source,
                            true,
                            BindingAccess::from_bools(true, false),
                        );
                        emit_address_site(
                            &mut emissions,
                            types,
                            decorations,
                            constants,
                            values,
                            target,
                            BindingAccess::from_bools(false, true),
                        );
                        emit_address_site(
                            &mut emissions,
                            types,
                            decorations,
                            constants,
                            values,
                            source,
                            BindingAccess::from_bools(true, false),
                        );
                    }
                    Op::ArrayLength | Op::UntypedPrefetchKHR => {
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            pointer_operand,
                            true,
                            BindingAccess::from_bools(true, false),
                        );
                    }
                    Op::UntypedArrayLengthKHR => {
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            instruction.operands.get(1).and_then(id_ref),
                            true,
                            BindingAccess::from_bools(true, false),
                        );
                    }
                    opcode if cooperative::is_memory_opcode(opcode) => {
                        for operand in cooperative::memory_operands(opcode) {
                            let pointer = instruction.operands.get(operand.index).and_then(id_ref);
                            let access = BindingAccess::from_bools(operand.read, operand.write);
                            emit_binding_sites(
                                &mut emissions,
                                origins,
                                descriptors,
                                pointer,
                                true,
                                access,
                            );
                            emit_address_site(
                                &mut emissions,
                                types,
                                decorations,
                                constants,
                                values,
                                pointer,
                                access,
                            );
                        }
                    }
                    opcode if is_atomic_opcode(opcode) => {
                        let read = opcode == Op::AtomicLoad;
                        let access = BindingAccess::from_bools(read, !read);
                        emit_binding_sites(
                            &mut emissions,
                            origins,
                            descriptors,
                            pointer_operand,
                            true,
                            access,
                        );
                        emit_address_site(
                            &mut emissions,
                            types,
                            decorations,
                            constants,
                            values,
                            pointer_operand,
                            access,
                        );
                    }
                    _ => {}
                }
                if !emissions.is_empty() {
                    sites.insert((function_index, block_index, instruction_index), emissions);
                }
            }
        }
    }
    sites
}

struct Emitter {
    base: Word,
    stage: u32,
    capacity: Word,
    uint: Word,
    ulong: Word,
    boolean: Word,
    zero: Word,
    one: Word,
    record_bytes: Word,
    header_bytes: Word,
    scope: Word,
    semantics: Word,
    phys_ptr: Word,
    value_kind: HashMap<Word, IndexValue>,
    next: Word,
    globals: Vec<Instruction>,
}

impl Emitter {
    fn append(
        &mut self,
        out: &mut Vec<Instruction>,
        opcode: Op,
        result_type: Word,
        operands: Vec<Operand>,
    ) -> Word {
        let id = self.next;
        self.next += 1;
        out.push(inst(opcode, Some(result_type), Some(id), operands));
        id
    }

    fn fresh(&mut self) -> Word {
        let id = self.next;
        self.next += 1;
        id
    }

    fn split_u64(&mut self, out: &mut Vec<Instruction>, value: Word) -> [Word; 2] {
        let low = self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(value)]);
        let shift = self.literal_u64(32);
        let high = self.append(
            out,
            Op::ShiftRightLogical,
            self.ulong,
            vec![Operand::IdRef(value), Operand::IdRef(shift)],
        );
        let high = self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(high)]);
        [low, high]
    }

    fn literal_u64(&mut self, value: u64) -> Word {
        let id = self.fresh();
        self.globals.push(inst(
            Op::Constant,
            Some(self.ulong),
            Some(id),
            vec![Operand::LiteralBit64(value)],
        ));
        id
    }

    fn convert_index(&mut self, out: &mut Vec<Instruction>, id: Word) -> Word {
        match self.value_kind.get(&id).copied() {
            Some(IndexValue::Uint32) => id,
            Some(IndexValue::Int32) => {
                self.append(out, Op::Bitcast, self.uint, vec![Operand::IdRef(id)])
            }
            Some(IndexValue::Uint64) => self.checked_index(out, id),
            Some(IndexValue::Int64) => {
                let bits = self.append(out, Op::Bitcast, self.ulong, vec![Operand::IdRef(id)]);
                self.checked_index(out, bits)
            }
            _ => self.zero,
        }
    }

    fn checked_index(&mut self, out: &mut Vec<Instruction>, value: Word) -> Word {
        let zero = self.literal_u64(0);
        let shift = self.literal_u64(32);
        let high = self.append(
            out,
            Op::ShiftRightLogical,
            self.ulong,
            vec![Operand::IdRef(value), Operand::IdRef(shift)],
        );
        let fits = self.append(
            out,
            Op::IEqual,
            self.boolean,
            vec![Operand::IdRef(high), Operand::IdRef(zero)],
        );
        let low = self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(value)]);
        let unknown = self.literal_u32(UNKNOWN_ELEMENT);
        self.append(
            out,
            Op::Select,
            self.uint,
            vec![
                Operand::IdRef(fits),
                Operand::IdRef(low),
                Operand::IdRef(unknown),
            ],
        )
    }

    fn store_word(&mut self, out: &mut Vec<Instruction>, address: Word, word: u32, value: Word) {
        let address = if word == 0 {
            address
        } else {
            let offset = self.literal_u64(u64::from(word) * 4);
            self.append(
                out,
                Op::IAdd,
                self.ulong,
                vec![Operand::IdRef(address), Operand::IdRef(offset)],
            )
        };
        let pointer = self.append(
            out,
            Op::ConvertUToPtr,
            self.phys_ptr,
            vec![Operand::IdRef(address)],
        );
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![
                Operand::IdRef(pointer),
                Operand::IdRef(value),
                Operand::MemoryAccess(MemoryAccess::ALIGNED),
                Operand::LiteralBit32(4),
            ],
        ));
    }

    fn emit_prefix(
        &mut self,
        out: &mut Vec<Instruction>,
        write_label: Word,
        merge_label: Word,
    ) -> Word {
        let base_ptr = self.append(
            out,
            Op::ConvertUToPtr,
            self.phys_ptr,
            vec![Operand::IdRef(self.base)],
        );
        let count = self.append(
            out,
            Op::AtomicIAdd,
            self.uint,
            vec![
                Operand::IdRef(base_ptr),
                Operand::IdScope(self.scope),
                Operand::IdMemorySemantics(self.semantics),
                Operand::IdRef(self.one),
            ],
        );
        let valid = self.append(
            out,
            Op::ULessThan,
            self.boolean,
            vec![Operand::IdRef(count), Operand::IdRef(self.capacity)],
        );
        out.push(inst(
            Op::SelectionMerge,
            None,
            None,
            vec![
                Operand::IdRef(merge_label),
                Operand::SelectionControl(rspirv::spirv::SelectionControl::NONE),
            ],
        ));
        out.push(inst(
            Op::BranchConditional,
            None,
            None,
            vec![
                Operand::IdRef(valid),
                Operand::IdRef(write_label),
                Operand::IdRef(merge_label),
            ],
        ));
        count
    }

    fn emit_block(&mut self, emission: Emission, count: Word) -> Vec<Instruction> {
        let mut out = Vec::new();
        let offset = self.append(
            &mut out,
            Op::IMul,
            self.uint,
            vec![Operand::IdRef(count), Operand::IdRef(self.record_bytes)],
        );
        let offset = self.append(
            &mut out,
            Op::IAdd,
            self.uint,
            vec![Operand::IdRef(offset), Operand::IdRef(self.header_bytes)],
        );
        let offset = self.append(
            &mut out,
            Op::UConvert,
            self.ulong,
            vec![Operand::IdRef(offset)],
        );
        let address = self.append(
            &mut out,
            Op::IAdd,
            self.ulong,
            vec![Operand::IdRef(self.base), Operand::IdRef(offset)],
        );
        let flags = match emission {
            Emission::Binding { access, .. } | Emission::BindingValue { access, .. } => {
                access_flags(access)
            }
            Emission::Address { access, .. } => access_flags(access),
        };
        let kind = match emission {
            Emission::Binding { .. } | Emission::BindingValue { .. } => KIND_BINDING,
            Emission::Address { .. } => KIND_ADDRESS,
        };
        let kind = self.literal_u32(kind);
        let flags = self.literal_u32(flags);
        let stage_value = self.stage;
        let stage = self.literal_u32(stage_value);
        self.store_word(&mut out, address, 0, kind);
        self.store_word(&mut out, address, 1, flags);
        self.store_word(&mut out, address, 2, stage);
        match emission {
            Emission::Binding {
                class,
                space,
                binding,
                element,
                ..
            } => {
                let class = self.literal_u32(class_code(class));
                let space = self.literal_u32(space);
                let binding = self.literal_u32(binding);
                let element = self.literal_u32(element);
                let zero = self.zero;
                self.store_word(&mut out, address, 3, class);
                self.store_word(&mut out, address, 4, space);
                self.store_word(&mut out, address, 5, binding);
                self.store_word(&mut out, address, 6, element);
                self.store_word(&mut out, address, 7, zero);
            }
            Emission::BindingValue {
                class,
                space,
                binding,
                element,
                ..
            } => {
                let class = self.literal_u32(class_code(class));
                let space = self.literal_u32(space);
                let binding = self.literal_u32(binding);
                let element = self.convert_index(&mut out, element);
                let zero = self.zero;
                self.store_word(&mut out, address, 3, class);
                self.store_word(&mut out, address, 4, space);
                self.store_word(&mut out, address, 5, binding);
                self.store_word(&mut out, address, 6, element);
                self.store_word(&mut out, address, 7, zero);
            }
            Emission::Address { pointer, size, .. } => {
                let value = self.append(
                    &mut out,
                    Op::ConvertPtrToU,
                    self.ulong,
                    vec![Operand::IdRef(pointer)],
                );
                let [low, high] = self.split_u64(&mut out, value);
                let zero = self.zero;
                let size = self.literal_u32(u32::try_from(size).unwrap_or(u32::MAX));
                self.store_word(&mut out, address, 3, zero);
                self.store_word(&mut out, address, 4, zero);
                self.store_word(&mut out, address, 5, low);
                self.store_word(&mut out, address, 6, high);
                self.store_word(&mut out, address, 7, size);
            }
        }
        out
    }

    fn literal_u32(&mut self, value: u32) -> Word {
        let id = self.fresh();
        self.globals.push(inst(
            Op::Constant,
            Some(self.uint),
            Some(id),
            vec![Operand::LiteralBit32(value)],
        ));
        id
    }
}

pub fn instrument(
    words: &[Word],
    stage: ShaderStage,
    spec_id: Option<u32>,
    capacity: u32,
) -> Result<Instrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::AccessTraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let mut edit = EditModule::parse(words)?;
    let types = edit.type_index();
    let decorations = DecorationIndex::collect(&edit.module);
    let constants = ConstantIndex::collect(&edit.module, &decorations);
    let values = collect_value_types(&edit.module);
    let descriptors = descriptor_variables(&types, &decorations);
    let origins = compute_origins(
        &edit.module,
        &types,
        &descriptors,
        &constants,
        &values,
        edit.preserved().raw(),
    );
    let sites = collect_sites(
        &edit.module,
        &types,
        &decorations,
        &constants,
        &values,
        &descriptors,
        &origins,
        edit.preserved().raw(),
    );
    if sites.is_empty() {
        return Ok(Instrumented {
            spirv: words.to_vec(),
            spec_id: spec_id.unwrap_or(crate::rewrite::DEFAULT_INSTRUMENT_SPEC_ID),
            capacity,
            sites: 0,
        });
    }
    let spec_id = resolve_instrument_spec_id(&edit, spec_id)?;
    prepare_physical_module(&mut edit);
    let base = emit_address_spec_constant(&mut edit, spec_id);
    let uint = edit.type_int(32, false);
    let ulong = edit.type_int(64, false);
    let boolean = edit.type_bool();
    let zero = edit.constant_u32(0);
    let one = edit.constant_u32(1);
    let capacity_id = edit.constant_u32(capacity);
    let record_bytes = edit.constant_u32(RECORD_BYTES);
    let header_bytes = edit.constant_u32(HEADER_BYTES);
    let scope = edit.constant_u32(Scope::Device as u32);
    let semantics = edit.constant_u32(MemorySemantics::RELAXED.bits());
    let phys_ptr = edit.type_pointer(StorageClass::PhysicalStorageBuffer, uint);
    let next = edit.fresh_id();
    let value_kind = values
        .iter()
        .map(|(&id, _)| (id, index_value_kind(&types, &values, id)))
        .collect();
    let mut emitter = Emitter {
        base,
        stage: stage_code(stage),
        capacity: capacity_id,
        uint,
        ulong,
        boolean,
        zero,
        one,
        record_bytes,
        header_bytes,
        scope,
        semantics,
        phys_ptr,
        value_kind,
        next,
        globals: Vec::new(),
    };
    let site_count = sites.values().map(Vec::len).sum();
    let functions = std::mem::take(&mut edit.module.functions);
    let mut rewritten = Vec::with_capacity(functions.len());
    let mut label_map: HashMap<Word, Word> = HashMap::new();
    for (function_index, function) in functions.into_iter().enumerate() {
        rewritten.push(rewrite_function(
            function,
            function_index,
            &sites,
            &mut emitter,
            &mut label_map,
        )?);
    }
    if !emitter.globals.is_empty() {
        edit.module.types_global_values.extend(emitter.globals);
    }
    edit.reserve_ids(emitter.next);
    edit.module.functions = rewritten;
    if !label_map.is_empty() {
        for function in &mut edit.module.functions {
            for block in &mut function.blocks {
                for instruction in &mut block.instructions {
                    if instruction.class.opcode != Op::Phi {
                        continue;
                    }
                    for pair in instruction.operands.chunks_mut(2) {
                        if let Some(Operand::IdRef(label)) = pair.get_mut(1)
                            && let Some(replacement) = label_map.get(label)
                        {
                            *label = *replacement;
                        }
                    }
                }
            }
        }
    }
    Ok(Instrumented {
        spirv: edit.assemble(),
        spec_id,
        capacity,
        sites: site_count,
    })
}

fn rewrite_function(
    function: Function,
    function_index: usize,
    sites: &HashMap<(usize, usize, usize), Vec<Emission>>,
    emitter: &mut Emitter,
    label_map: &mut HashMap<Word, Word>,
) -> Result<Function> {
    let mut rewritten = Function {
        def: function.def,
        end: function.end,
        parameters: function.parameters,
        blocks: Vec::new(),
    };
    for (block_index, block) in function.blocks.into_iter().enumerate() {
        let original_label = block
            .label
            .as_ref()
            .and_then(|label| label.result_id)
            .expect("parsed SPIR-V block carries a label");
        let mut pending_label = block.label;
        let mut pending = Vec::new();
        for (instruction_index, instruction) in block.instructions.into_iter().enumerate() {
            if let Some(emissions) = sites.get(&(function_index, block_index, instruction_index)) {
                for emission in emissions {
                    let iteration = *emission;
                    let merge_label = emitter.fresh();
                    let write_label = emitter.fresh();
                    let mut prefix = Vec::new();
                    let count = emitter.emit_prefix(&mut prefix, write_label, merge_label);
                    pending.extend(prefix);
                    rewritten.blocks.push(Block {
                        label: pending_label.take(),
                        instructions: std::mem::take(&mut pending),
                    });
                    let mut writes = emitter.emit_block(iteration, count);
                    writes.push(inst(
                        Op::Branch,
                        None,
                        None,
                        vec![Operand::IdRef(merge_label)],
                    ));
                    rewritten.blocks.push(Block {
                        label: Some(inst(Op::Label, None, Some(write_label), vec![])),
                        instructions: writes,
                    });
                    pending_label = Some(inst(Op::Label, None, Some(merge_label), vec![]));
                }
            }
            pending.push(instruction);
        }
        let final_label = pending_label
            .as_ref()
            .and_then(|label| label.result_id)
            .unwrap_or(original_label);
        label_map.insert(original_label, final_label);
        rewritten.blocks.push(Block {
            label: pending_label,
            instructions: pending,
        });
    }
    Ok(rewritten)
}

pub fn decode_records(bytes: &[u8], capacity: u32) -> Result<DynamicAccess> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::AccessTraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let needed = HEADER_BYTES as usize + capacity as usize * RECORD_BYTES as usize;
    if bytes.len() < needed {
        return Err(Error::AccessTraceBuffer {
            bytes: bytes.len(),
            capacity,
            needed,
        });
    }
    let total = read_u32(bytes, 0);
    let written = total.min(capacity);
    let truncated = total > capacity;
    type StageRecords = (
        BTreeMap<(Binding, u32), BindingAccess>,
        BTreeSet<AddressAccess>,
        BTreeMap<u32, BindingAccess>,
    );
    let mut staged: BTreeMap<u32, StageRecords> = BTreeMap::new();
    let mut unresolved: BTreeMap<u32, bool> = BTreeMap::new();
    for slot in 0..written {
        let base = HEADER_BYTES as usize + slot as usize * RECORD_BYTES as usize;
        let kind = read_u32(bytes, base);
        let flags = read_u32(bytes, base + 4);
        let access = BindingAccess::from_bools(flags & ACCESS_READ != 0, flags & ACCESS_WRITE != 0);
        let stage = read_u32(bytes, base + 8);
        if stage_from_code(stage).is_none() {
            return Err(Error::AccessTraceRecord { slot, kind: stage });
        }
        let entry = staged.entry(stage).or_default();
        match kind {
            KIND_BINDING => {
                let class = class_from_code(read_u32(bytes, base + 12))
                    .ok_or(Error::AccessTraceRecord { slot, kind })?;
                let space = read_u32(bytes, base + 16);
                let binding = read_u32(bytes, base + 20);
                let element = read_u32(bytes, base + 24);
                if element == UNKNOWN_ELEMENT {
                    unresolved.insert(stage, true);
                }
                let key = (Binding::new(class, space, binding), element);
                entry
                    .0
                    .entry(key)
                    .and_modify(|existing| {
                        existing.read |= access.read;
                        existing.write |= access.write;
                    })
                    .or_insert(access);
            }
            KIND_ADDRESS => {
                let low = read_u32(bytes, base + 20);
                let high = read_u32(bytes, base + 24);
                let address = u64::from(low) | (u64::from(high) << 32);
                let size = u64::from(read_u32(bytes, base + 28));
                if access.read || access.write {
                    entry.1.insert(AddressAccess {
                        address,
                        size,
                        access,
                    });
                }
            }
            KIND_HEAP => {
                let index = read_u32(bytes, base + 24);
                if index == UNKNOWN_ELEMENT {
                    unresolved.insert(stage, true);
                }
                if access.read || access.write {
                    entry
                        .2
                        .entry(index)
                        .and_modify(|existing| {
                            existing.read |= access.read;
                            existing.write |= access.write;
                        })
                        .or_insert(access);
                }
            }
            _ => return Err(Error::AccessTraceRecord { slot, kind }),
        }
    }
    let mut stages = Vec::new();
    for (stage, (bindings, addresses, heaps)) in staged {
        let Some(stage) = stage_from_code(stage) else {
            continue;
        };
        let bindings = bindings
            .into_iter()
            .map(|((binding, element), access)| BindingElementAccess {
                binding,
                element,
                access,
            })
            .collect();
        let heaps = heaps
            .into_iter()
            .map(|(index, access)| HeapElementAccess { index, access })
            .collect();
        let addresses = coalesce_addresses(addresses);
        stages.push(StageAccess {
            stage,
            bindings,
            heaps,
            addresses,
            unresolved: unresolved.get(&stage_code(stage)).copied().unwrap_or(false),
            truncated,
        });
    }
    Ok(DynamicAccess {
        stages,
        total,
        truncated,
    })
}

fn coalesce_addresses(addresses: BTreeSet<AddressAccess>) -> Vec<AddressAccess> {
    let mut sorted: Vec<AddressAccess> = addresses.into_iter().collect();
    sorted.sort_by_key(|entry| (entry.address, entry.size));
    let mut merged: Vec<AddressAccess> = Vec::new();
    for entry in sorted {
        if entry.size == 0 {
            if !merged.contains(&entry) {
                merged.push(entry);
            }
            continue;
        }
        let end = entry.address.saturating_add(entry.size);
        if let Some(last) = merged.last_mut()
            && last.size != 0
        {
            let last_end = last.address.saturating_add(last.size);
            if entry.address <= last_end {
                let combined = last_end.max(end);
                last.size = combined.saturating_sub(last.address);
                last.access.read |= entry.access.read;
                last.access.write |= entry.access.write;
                continue;
            }
        }
        merged.push(entry);
    }
    merged
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("access trace buffer holds whole words"),
    )
}

pub type EncodedRecord = (
    ShaderStage,
    BindingAccess,
    Binding,
    Option<u32>,
    Option<(u64, u64)>,
);

pub fn encode_records(records: &[EncodedRecord], capacity: u32) -> Vec<u8> {
    let mut out =
        Vec::with_capacity(HEADER_BYTES as usize + capacity as usize * RECORD_BYTES as usize);
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 12]);
    for (stage, access, binding, element, address) in records {
        let mut record = [0u8; RECORD_BYTES as usize];
        match address {
            Some((address, size)) => {
                record[0..4].copy_from_slice(&KIND_ADDRESS.to_le_bytes());
                record[4..8].copy_from_slice(&access_flags(*access).to_le_bytes());
                record[8..12].copy_from_slice(&stage_code(*stage).to_le_bytes());
                record[20..24].copy_from_slice(&(*address as u32).to_le_bytes());
                record[24..28].copy_from_slice(&((*address >> 32) as u32).to_le_bytes());
                record[28..32]
                    .copy_from_slice(&u32::try_from(*size).unwrap_or(u32::MAX).to_le_bytes());
            }
            None => {
                record[0..4].copy_from_slice(&KIND_BINDING.to_le_bytes());
                record[4..8].copy_from_slice(&access_flags(*access).to_le_bytes());
                record[8..12].copy_from_slice(&stage_code(*stage).to_le_bytes());
                record[12..16].copy_from_slice(&class_code(binding.class).to_le_bytes());
                record[16..20].copy_from_slice(&binding.space.to_le_bytes());
                record[20..24].copy_from_slice(&binding.binding.to_le_bytes());
                record[24..28].copy_from_slice(&element.unwrap_or(UNKNOWN_ELEMENT).to_le_bytes());
            }
        }
        out.extend_from_slice(&record);
    }
    out.resize(
        HEADER_BYTES as usize + capacity as usize * RECORD_BYTES as usize,
        0,
    );
    out
}
