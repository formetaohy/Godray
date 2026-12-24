use std::collections::{HashMap, HashSet};

use rspirv::binary::{Assemble, Consumer, ParseAction};
use rspirv::dr::{Instruction, Loader, Module, ModuleHeader, Operand};
use rspirv::spirv::{AddressingModel, Capability, Decoration, Dim, Op, StorageClass, Word};

use crate::error::{Error, Result};
use crate::interface::FloatEncoding;
use crate::raw::{self, RawIndex, RawInstruction, RawType};

pub(crate) fn add_origins<T: Ord>(
    origins: &mut HashMap<u32, std::collections::BTreeSet<T>>,
    id: u32,
    incoming: impl IntoIterator<Item = T>,
) -> bool {
    let entry = origins.entry(id).or_default();
    let before = entry.len();
    entry.extend(incoming);
    entry.len() != before
}

pub(crate) fn peel_array(types: &TypeIndex, type_id: u32) -> Option<u32> {
    let mut current = type_id;
    for _ in 0..16 {
        match types.node(current)? {
            TypeNode::Array { element, .. } | TypeNode::RuntimeArray { element } => {
                current = *element;
            }
            _ => return Some(current),
        }
    }
    None
}

pub(crate) fn value_types(module: &Module) -> HashMap<Word, Word> {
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

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TypeNode {
    Void,
    Bool,
    Int {
        width: u32,
        signed: bool,
    },
    Float {
        width: u32,
        encoding: FloatEncoding,
    },
    Vector {
        component: u32,
        count: u32,
    },
    Matrix {
        column: u32,
        count: u32,
    },
    Array {
        element: u32,
        length: u32,
    },
    RuntimeArray {
        element: u32,
    },
    Struct {
        members: Vec<u32>,
    },
    Pointer {
        storage: StorageClass,
        pointee: u32,
    },
    Image {
        dim: Dim,
        depth: u32,
        arrayed: bool,
        multisampled: bool,
        sampled: u32,
        format: u32,
    },
    Sampler,
    SampledImage {
        image: u32,
    },
    AccelerationStructure,
    CooperativeMatrix {
        component: u32,
        scope: u32,
        rows: u32,
        columns: u32,
        usage: u32,
    },
    CooperativeVector {
        component: u32,
        count: u32,
    },
    CooperativeVectorMatrix {
        component: u32,
        rows: u32,
        columns: u32,
        usage: u32,
    },
    TensorArm {
        element: u32,
        rank: Option<u32>,
        shape: Vec<u32>,
    },
    Other,
}

impl TypeNode {
    pub fn struct_members(&self) -> &[u32] {
        match self {
            TypeNode::Struct { members } => members,
            _ => &[],
        }
    }
}

#[derive(Default)]
pub struct TypeIndex {
    pub nodes: HashMap<u32, TypeNode>,
    pub variables: HashMap<u32, (u32, StorageClass)>,
    pub untyped_variables: HashMap<u32, UntypedVariable>,
    pub untyped_pointers: HashMap<u32, StorageClass>,
    pub buffer_types: HashMap<u32, StorageClass>,
}

#[derive(Clone, Copy)]
pub struct UntypedVariable {
    pub storage: StorageClass,
    pub data_type: Option<u32>,
}

impl TypeIndex {
    pub fn collect(module: &Module) -> Self {
        Self::collect_with(module, None)
    }

    pub fn collect_preserved(module: &Module, edits: Option<&PreservedEdits>) -> Self {
        Self::collect_with(module, edits.map(PreservedEdits::raw))
    }

    fn collect_with(module: &Module, raw: Option<&RawIndex>) -> Self {
        let long_vectors = raw.is_some_and(|raw| raw.long_vector)
            || module.capabilities.iter().any(|instruction| {
                matches!(
                    instruction.operands.first(),
                    Some(Operand::Capability(
                        Capability::LongVectorEXT | Capability::CooperativeVectorNV
                    ))
                )
            })
            || module.extensions.iter().any(|instruction| {
                matches!(
                    instruction.operands.first(),
                    Some(Operand::LiteralString(extension))
                        if matches!(
                            extension.as_str(),
                            "SPV_EXT_long_vector" | "SPV_EXT_cooperative_vector"
                        )
                )
            });
        let constants: HashMap<u32, u32> = module
            .types_global_values
            .iter()
            .filter_map(|instruction| {
                if instruction.class.opcode != Op::Constant
                    && instruction.class.opcode != Op::SpecConstant
                {
                    return None;
                }
                let result = instruction.result_id?;
                let value = match instruction.operands.as_slice() {
                    [Operand::LiteralBit32(value)] => *value,
                    [Operand::LiteralBit64(value)] => u32::try_from(*value).ok()?,
                    _ => return None,
                };
                Some((result, value))
            })
            .collect();
        let shape_constants: HashMap<u32, Vec<u32>> = module
            .types_global_values
            .iter()
            .filter_map(|instruction| {
                if instruction.class.opcode != Op::ConstantComposite {
                    return None;
                }
                let result = instruction.result_id?;
                let values = instruction
                    .operands
                    .iter()
                    .map(|operand| match operand {
                        Operand::IdRef(id) => constants.get(id).copied(),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((result, values))
            })
            .collect();
        let word = |operand: &Operand| match operand {
            Operand::IdRef(id) | Operand::IdScope(id) | Operand::IdMemorySemantics(id) => Some(*id),
            _ => None,
        };
        let constant = |operand: Option<&Operand>| {
            operand
                .and_then(word)
                .map(|id| constants.get(&id).copied().unwrap_or(0))
                .unwrap_or(0)
        };
        let mut index = TypeIndex::default();
        for instruction in &module.types_global_values {
            let Some(result_id) = instruction.result_id else {
                continue;
            };
            if matches!(
                instruction.class.opcode,
                Op::Variable | Op::UntypedVariableKHR
            ) {
                continue;
            }
            if instruction.class.opcode == Op::TypeUntypedPointerKHR {
                if let [Operand::StorageClass(storage)] = instruction.operands.as_slice() {
                    index.untyped_pointers.insert(result_id, *storage);
                }
                continue;
            }
            if instruction.class.opcode == Op::TypeBufferEXT {
                if let [Operand::StorageClass(storage)] = instruction.operands.as_slice() {
                    index.buffer_types.insert(result_id, *storage);
                }
                continue;
            }
            let node = match instruction.class.opcode {
                Op::TypeVoid => TypeNode::Void,
                Op::TypeBool => TypeNode::Bool,
                Op::TypeInt => {
                    let [Operand::LiteralBit32(width), Operand::LiteralBit32(signed)] =
                        instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    if !matches!(*width, 8 | 16 | 32 | 64) {
                        continue;
                    }
                    TypeNode::Int {
                        width: *width,
                        signed: *signed != 0,
                    }
                }
                Op::TypeFloat => {
                    let (width, encoding) = match instruction.operands.as_slice() {
                        [Operand::LiteralBit32(width)] => (*width, FloatEncoding::Ieee),
                        [Operand::LiteralBit32(width), Operand::FPEncoding(encoding)] => {
                            let Some(encoding) = FloatEncoding::from_spirv(*encoding as u32) else {
                                continue;
                            };
                            (*width, encoding)
                        }
                        _ => continue,
                    };
                    let valid_width = match encoding {
                        FloatEncoding::Ieee => matches!(width, 16 | 32 | 64),
                        _ => encoding.bits() == width,
                    };
                    if !valid_width {
                        continue;
                    }
                    TypeNode::Float { width, encoding }
                }
                Op::TypeVector => {
                    let [Operand::IdRef(component), Operand::LiteralBit32(count)] =
                        instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    if *count == 0
                        || (*count == 1 && !long_vectors)
                        || (*count > 4 && !long_vectors)
                    {
                        continue;
                    }
                    TypeNode::Vector {
                        component: *component,
                        count: *count,
                    }
                }
                Op::TypeMatrix => {
                    let [Operand::IdRef(column), Operand::LiteralBit32(count)] =
                        instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    if !(2..=4).contains(count) {
                        continue;
                    }
                    TypeNode::Matrix {
                        column: *column,
                        count: *count,
                    }
                }
                Op::TypeArray => {
                    let [Operand::IdRef(element), Operand::IdRef(length)] =
                        instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    TypeNode::Array {
                        element: *element,
                        length: *length,
                    }
                }
                Op::TypeRuntimeArray => {
                    let [Operand::IdRef(element)] = instruction.operands.as_slice() else {
                        continue;
                    };
                    TypeNode::RuntimeArray { element: *element }
                }
                Op::TypeStruct => TypeNode::Struct {
                    members: instruction.operands.iter().filter_map(id_ref).collect(),
                },
                Op::TypePointer => {
                    let [Operand::StorageClass(storage), Operand::IdRef(pointee)] =
                        instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    TypeNode::Pointer {
                        storage: *storage,
                        pointee: *pointee,
                    }
                }
                Op::TypeImage => {
                    let [
                        Operand::IdRef(_sampled_type),
                        Operand::Dim(dim),
                        Operand::LiteralBit32(depth),
                        Operand::LiteralBit32(arrayed),
                        Operand::LiteralBit32(multisampled),
                        Operand::LiteralBit32(sampled),
                        Operand::ImageFormat(format),
                        ..,
                    ] = instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    TypeNode::Image {
                        dim: *dim,
                        depth: *depth,
                        arrayed: *arrayed != 0,
                        multisampled: *multisampled != 0,
                        sampled: *sampled,
                        format: *format as u32,
                    }
                }
                Op::TypeSampler => TypeNode::Sampler,
                Op::TypeSampledImage => {
                    let [Operand::IdRef(image)] = instruction.operands.as_slice() else {
                        continue;
                    };
                    TypeNode::SampledImage { image: *image }
                }
                Op::TypeAccelerationStructureKHR => TypeNode::AccelerationStructure,
                Op::TypeTensorARM => {
                    let Some(Operand::IdRef(element)) = instruction.operands.first() else {
                        continue;
                    };
                    let rank = instruction.operands.get(1).and_then(|operand| {
                        word(operand).and_then(|id| constants.get(&id).copied())
                    });
                    let shape = instruction
                        .operands
                        .get(2)
                        .and_then(&word)
                        .and_then(|id| shape_constants.get(&id).cloned())
                        .unwrap_or_default();
                    TypeNode::TensorArm {
                        element: *element,
                        rank,
                        shape,
                    }
                }
                Op::TypeCooperativeMatrixKHR => {
                    let operands = &instruction.operands;
                    let [component, scope, rows, columns, usage] = operands.as_slice() else {
                        continue;
                    };
                    let Some(component) = word(component) else {
                        continue;
                    };
                    TypeNode::CooperativeMatrix {
                        component,
                        scope: constant(Some(scope)),
                        rows: constant(Some(rows)),
                        columns: constant(Some(columns)),
                        usage: constant(Some(usage)),
                    }
                }
                Op::TypeCooperativeMatrixNV => {
                    let [component, scope, rows, columns] = instruction.operands.as_slice() else {
                        continue;
                    };
                    let Some(component) = word(component) else {
                        continue;
                    };
                    TypeNode::CooperativeMatrix {
                        component,
                        scope: constant(Some(scope)),
                        rows: constant(Some(rows)),
                        columns: constant(Some(columns)),
                        usage: 0,
                    }
                }
                Op::TypeVectorIdEXT => {
                    let [component, count] = instruction.operands.as_slice() else {
                        continue;
                    };
                    let Some(component) = word(component) else {
                        continue;
                    };
                    TypeNode::CooperativeVector {
                        component,
                        count: constant(Some(count)),
                    }
                }
                _ => continue,
            };
            index.nodes.insert(result_id, node);
        }
        if let Some(raw) = raw {
            for (result_id, raw_type) in &raw.types {
                let RawType::CooperativeVectorMatrix {
                    component,
                    rows,
                    columns,
                    usage,
                } = raw_type;
                if let (Some(component), Some(rows), Some(columns), Some(usage)) = (
                    constants.get(component).copied(),
                    constants.get(rows).copied(),
                    constants.get(columns).copied(),
                    constants.get(usage).copied(),
                ) {
                    index.nodes.insert(
                        *result_id,
                        TypeNode::CooperativeVectorMatrix {
                            component,
                            rows,
                            columns,
                            usage,
                        },
                    );
                }
            }
            for (result_id, instruction) in &raw.instructions {
                if instruction.opcode != Op::TypeFloat as u16 || instruction.words.len() != 4 {
                    continue;
                }
                let width = instruction.words[2];
                let Some(encoding) = FloatEncoding::from_spirv(instruction.words[3]) else {
                    continue;
                };
                if encoding.bits() == width {
                    index
                        .nodes
                        .insert(*result_id, TypeNode::Float { width, encoding });
                }
            }
        }
        for instruction in &module.types_global_values {
            let Some(result_id) = instruction.result_id else {
                continue;
            };
            match instruction.class.opcode {
                Op::Variable => {
                    let (Some(result_type), Some(Operand::StorageClass(storage))) =
                        (instruction.result_type, instruction.operands.first())
                    else {
                        continue;
                    };
                    if index.untyped_pointers.contains_key(&result_type) {
                        let data_type = match instruction.operands.get(1) {
                            Some(Operand::IdRef(data_type)) => Some(*data_type),
                            _ => None,
                        };
                        index.untyped_variables.insert(
                            result_id,
                            UntypedVariable {
                                storage: *storage,
                                data_type,
                            },
                        );
                    } else {
                        index.variables.insert(result_id, (result_type, *storage));
                    }
                }
                Op::UntypedVariableKHR => {
                    let Some(Operand::StorageClass(storage)) = instruction.operands.first() else {
                        continue;
                    };
                    let data_type = match instruction.operands.get(1) {
                        Some(Operand::IdRef(data_type)) => Some(*data_type),
                        _ => None,
                    };
                    index.untyped_variables.insert(
                        result_id,
                        UntypedVariable {
                            storage: *storage,
                            data_type,
                        },
                    );
                }
                _ => {}
            }
        }
        index
    }

    pub fn node(&self, type_id: u32) -> Option<&TypeNode> {
        self.nodes.get(&type_id)
    }

    pub fn pointee(&self, pointer_type: u32) -> Option<u32> {
        match self.nodes.get(&pointer_type)? {
            TypeNode::Pointer { pointee, .. } => Some(*pointee),
            _ => None,
        }
    }

    pub fn pointer_storage(&self, pointer_type: u32) -> Option<StorageClass> {
        match self.nodes.get(&pointer_type) {
            Some(TypeNode::Pointer { storage, .. }) => Some(*storage),
            _ => self.untyped_pointers.get(&pointer_type).copied(),
        }
    }

    pub fn buffer_storage(&self, type_id: u32) -> Option<StorageClass> {
        self.buffer_types.get(&type_id).copied()
    }

    pub fn variable_pointee(&self, variable: u32) -> Option<u32> {
        if let Some((pointer_type, _)) = self.variables.get(&variable) {
            return self.pointee(*pointer_type);
        }
        self.untyped_variables.get(&variable)?.data_type
    }

    pub fn variable_storage(&self, variable: u32) -> Option<StorageClass> {
        if let Some((_, storage)) = self.variables.get(&variable) {
            return Some(*storage);
        }
        self.untyped_variables
            .get(&variable)
            .map(|entry| entry.storage)
    }
}

pub type DecorationEntry = Vec<(Decoration, Vec<Operand>)>;

#[derive(Default)]
pub struct DecorationIndex {
    pub targets: HashMap<u32, DecorationEntry>,
    pub members: HashMap<(u32, u32), DecorationEntry>,
}

impl DecorationIndex {
    pub fn collect(module: &Module) -> Self {
        let mut index = DecorationIndex::default();
        for instruction in &module.annotations {
            match instruction.class.opcode {
                Op::Decorate | Op::DecorateId => {
                    let [
                        Operand::IdRef(target),
                        Operand::Decoration(decoration),
                        parameters @ ..,
                    ] = instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    index
                        .targets
                        .entry(*target)
                        .or_default()
                        .push((*decoration, parameters.to_vec()));
                }
                Op::MemberDecorate | Op::MemberDecorateIdEXT => {
                    let [
                        Operand::IdRef(structure),
                        Operand::LiteralBit32(member),
                        Operand::Decoration(decoration),
                        parameters @ ..,
                    ] = instruction.operands.as_slice()
                    else {
                        continue;
                    };
                    index
                        .members
                        .entry((*structure, *member))
                        .or_default()
                        .push((*decoration, parameters.to_vec()));
                }
                _ => {}
            }
        }
        index
    }

    pub fn lit(&self, target: u32, decoration: Decoration) -> Option<u32> {
        self.targets
            .get(&target)?
            .iter()
            .find_map(|(deco, parameters)| {
                if *deco != decoration {
                    return None;
                }
                match parameters.as_slice() {
                    [Operand::LiteralBit32(value)] => Some(*value),
                    _ => None,
                }
            })
    }

    pub fn id_lit(&self, target: u32, decoration: Decoration) -> Option<u32> {
        self.targets
            .get(&target)?
            .iter()
            .find_map(|(deco, parameters)| {
                if *deco != decoration {
                    return None;
                }
                match parameters.as_slice() {
                    [Operand::IdRef(value)] => Some(*value),
                    _ => None,
                }
            })
    }

    pub fn built_in(&self, target: u32) -> Option<rspirv::spirv::BuiltIn> {
        self.targets
            .get(&target)?
            .iter()
            .find_map(|(deco, parameters)| {
                if *deco != Decoration::BuiltIn {
                    return None;
                }
                match parameters.as_slice() {
                    [Operand::BuiltIn(built_in)] => Some(*built_in),
                    _ => None,
                }
            })
    }

    pub fn has(&self, target: u32, decoration: Decoration) -> bool {
        self.targets
            .get(&target)
            .is_some_and(|entries| entries.iter().any(|(deco, _)| *deco == decoration))
    }

    pub fn member_lit(&self, structure: u32, member: u32, decoration: Decoration) -> Option<u32> {
        self.members
            .get(&(structure, member))?
            .iter()
            .find_map(|(deco, parameters)| {
                if *deco != decoration {
                    return None;
                }
                match parameters.as_slice() {
                    [Operand::LiteralBit32(value)] => Some(*value),
                    _ => None,
                }
            })
    }

    pub fn member_id_lit(
        &self,
        structure: u32,
        member: u32,
        decoration: Decoration,
    ) -> Option<u32> {
        self.members
            .get(&(structure, member))?
            .iter()
            .find_map(|(deco, parameters)| {
                if *deco != decoration {
                    return None;
                }
                match parameters.as_slice() {
                    [Operand::IdRef(value)] => Some(*value),
                    _ => None,
                }
            })
    }

    pub fn member_built_in(&self, structure: u32, member: u32) -> Option<rspirv::spirv::BuiltIn> {
        self.members
            .get(&(structure, member))?
            .iter()
            .find_map(|(deco, parameters)| {
                if *deco != Decoration::BuiltIn {
                    return None;
                }
                match parameters.as_slice() {
                    [Operand::BuiltIn(built_in)] => Some(*built_in),
                    _ => None,
                }
            })
    }

    pub fn member_has(&self, structure: u32, member: u32, decoration: Decoration) -> bool {
        self.members
            .get(&(structure, member))
            .is_some_and(|entries| entries.iter().any(|(deco, _)| *deco == decoration))
    }
}

#[derive(Default)]
pub struct ConstantIndex {
    pub u32_values: HashMap<u32, u32>,
    pub spec_ids: HashMap<u32, u32>,
}

impl ConstantIndex {
    pub fn collect(module: &Module, decorations: &DecorationIndex) -> Self {
        let mut index = ConstantIndex::default();
        for instruction in &module.types_global_values {
            let Some(result_id) = instruction.result_id else {
                continue;
            };
            match instruction.class.opcode {
                Op::Constant | Op::SpecConstant => {
                    if let [Operand::LiteralBit32(value)] = instruction.operands.as_slice() {
                        index.u32_values.insert(result_id, *value);
                    }
                    if instruction.class.opcode == Op::SpecConstant
                        && let Some(spec_id) = decorations.lit(result_id, Decoration::SpecId)
                    {
                        index.spec_ids.insert(spec_id, result_id);
                    }
                }
                Op::SpecConstantComposite | Op::ConstantComposite => {}
                _ => {}
            }
        }
        index
    }

    pub fn u32(&self, id: u32) -> Option<u32> {
        self.u32_values.get(&id).copied()
    }
}

pub fn literal32(operand: &Operand) -> Option<u32> {
    match operand {
        Operand::LiteralBit32(value) => Some(*value),
        _ => None,
    }
}

pub fn id_ref(operand: &Operand) -> Option<u32> {
    match operand {
        Operand::IdRef(id) => Some(*id),
        _ => None,
    }
}

#[derive(Default)]
struct ModuleLoader {
    loader: Loader,
    execution_mode_ids: Vec<Instruction>,
}

impl Consumer for ModuleLoader {
    fn initialize(&mut self) -> ParseAction {
        self.loader.initialize()
    }

    fn finalize(&mut self) -> ParseAction {
        self.loader.finalize()
    }

    fn consume_header(&mut self, header: ModuleHeader) -> ParseAction {
        self.loader.consume_header(header)
    }

    fn consume_instruction(&mut self, instruction: Instruction) -> ParseAction {
        if instruction.class.opcode == Op::ExecutionModeId {
            self.execution_mode_ids.push(instruction);
            return ParseAction::Continue;
        }
        self.loader.consume_instruction(instruction)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnsupportedKind {
    Result,
    None,
}

fn unsupported_kind(opcode: u16) -> Option<UnsupportedKind> {
    match raw::shape(opcode)? {
        raw::RawShape::Result => Some(UnsupportedKind::Result),
        raw::RawShape::Unit => Some(UnsupportedKind::None),
        raw::RawShape::Managed => None,
    }
}

enum KnownRewrite {
    Keep,
    Drop,
    Replace(Vec<u32>),
}

fn code_in(total: usize, opcode: u32) -> u32 {
    ((total as u32) << 16) | opcode
}

fn rewrite_known(opcode: u16, instruction: &[u32]) -> KnownRewrite {
    use rspirv::spirv::{
        BuiltIn, Capability, Decoration, ExecutionMode, ImageFormat, LinkageType, Op,
        SourceLanguage,
    };
    let op = opcode as u32;
    if instruction.is_empty() {
        return KnownRewrite::Keep;
    }
    if op == Op::Capability as u32 {
        if let Some(value) = instruction.get(1)
            && Capability::from_u32(*value).is_none()
        {
            return KnownRewrite::Drop;
        }
        return KnownRewrite::Keep;
    }
    if op == Op::Source as u32 {
        if let Some(value) = instruction.get(1)
            && SourceLanguage::from_u32(*value).is_none()
        {
            let mut replaced = instruction.to_vec();
            replaced[1] = SourceLanguage::Unknown as u32;
            return KnownRewrite::Replace(replaced);
        }
        return KnownRewrite::Keep;
    }
    if op == Op::TypeFloat as u32 && instruction.len() > 4 {
        let mut replaced = instruction[..3].to_vec();
        replaced[0] = code_in(3, op);
        return KnownRewrite::Replace(replaced);
    }
    if op == Op::TypeImage as u32
        && let Some(value) = instruction.get(8)
        && ImageFormat::from_u32(*value).is_none()
    {
        let mut replaced = instruction.to_vec();
        replaced[8] = ImageFormat::Unknown as u32;
        return KnownRewrite::Replace(replaced);
    }
    if (op == Op::ExecutionMode as u32 || op == Op::ExecutionModeId as u32)
        && let Some(value) = instruction.get(2)
        && ExecutionMode::from_u32(*value).is_none()
    {
        return KnownRewrite::Drop;
    }
    let decoration_index = match op {
        value
            if value == Op::Decorate as u32
                || value == Op::DecorateId as u32
                || value == Op::DecorateString as u32 =>
        {
            Some(2)
        }
        value if value == Op::MemberDecorate as u32 || value == Op::MemberDecorateString as u32 => {
            Some(3)
        }
        _ => None,
    };
    if let Some(index) = decoration_index
        && let Some(value) = instruction.get(index)
    {
        let Some(decoration) = Decoration::from_u32(*value) else {
            return KnownRewrite::Drop;
        };
        if decoration == Decoration::BuiltIn
            && let Some(built_in) = instruction.get(index + 1)
            && BuiltIn::from_u32(*built_in).is_none()
        {
            return KnownRewrite::Drop;
        }
        if decoration == Decoration::LinkageAttributes {
            let mut cursor = index + 1;
            while let Some(word) = instruction.get(cursor) {
                if word.to_le_bytes().contains(&0) {
                    if let Some(linkage) = instruction.get(cursor + 1)
                        && LinkageType::from_u32(*linkage).is_none()
                    {
                        return KnownRewrite::Drop;
                    }
                    break;
                }
                cursor += 1;
            }
        }
    }
    KnownRewrite::Keep
}

#[derive(Clone)]
pub struct PreservedEdits {
    capabilities: Vec<Vec<u32>>,
    execution_modes: Vec<Vec<u32>>,
    decorations: Vec<Vec<u32>>,
    undef: HashMap<u32, Vec<u32>>,
    opaque_types: HashMap<u32, Vec<u32>>,
    synthetic_types: HashSet<u32>,
    raw: RawIndex,
    pub complete: bool,
    pub altered_function: bool,
    pub altered_semantics: bool,
    pub dropped_decorations: bool,
    pub dropped_annotation_targets: Vec<(u32, u32)>,
    pub unpreservable_opcode: Option<u16>,
}

impl Default for PreservedEdits {
    fn default() -> Self {
        Self {
            capabilities: Vec::new(),
            execution_modes: Vec::new(),
            decorations: Vec::new(),
            undef: HashMap::new(),
            opaque_types: HashMap::new(),
            synthetic_types: HashSet::new(),
            raw: RawIndex::default(),
            complete: true,
            altered_function: false,
            altered_semantics: false,
            dropped_decorations: false,
            dropped_annotation_targets: Vec::new(),
            unpreservable_opcode: None,
        }
    }
}

impl PreservedEdits {
    fn has_any(&self) -> bool {
        !self.capabilities.is_empty()
            || !self.execution_modes.is_empty()
            || !self.decorations.is_empty()
            || !self.undef.is_empty()
            || !self.opaque_types.is_empty()
            || !self.synthetic_types.is_empty()
            || !self.raw.is_empty()
    }

    pub(crate) fn raw(&self) -> &RawIndex {
        &self.raw
    }

    pub(crate) fn capability_instructions(&self) -> &[Vec<u32>] {
        &self.capabilities
    }

    pub(crate) fn execution_modes(&self) -> &[Vec<u32>] {
        &self.execution_modes
    }

    pub(crate) fn synthetic_types(&self) -> &HashSet<u32> {
        &self.synthetic_types
    }

    pub(crate) fn decoration_instructions(&self) -> &[Vec<u32>] {
        &self.decorations
    }

    fn record(&mut self, opcode: u16) {
        self.unpreservable_opcode.get_or_insert(opcode);
    }

    fn fail(&mut self, opcode: u16) {
        self.complete = false;
        self.record(opcode);
    }

    pub fn unpreserved_opcode(&self) -> Option<u32> {
        if self.complete && !self.altered_semantics {
            return None;
        }
        Some(u32::from(self.unpreservable_opcode.unwrap_or(0)))
    }

    pub fn raw_disassembly_entries(&self) -> impl Iterator<Item = (u32, u16, String)> + '_ {
        let mut entries = Vec::new();
        for (&id, instruction) in &self.raw.instructions {
            let text = crate::raw::text(instruction);
            if !text.is_empty() {
                entries.push((id, instruction.opcode, text));
            }
        }
        for (&id, words) in &self.undef {
            let Some(&header) = words.first() else {
                continue;
            };
            let instruction = RawInstruction {
                opcode: (header & 0xffff) as u16,
                words: words.clone(),
            };
            let text = crate::raw::text(&instruction);
            if !text.is_empty() {
                entries.push((id, instruction.opcode, text));
            }
        }
        entries.into_iter()
    }
}

pub struct SanitizedModule {
    pub words: Vec<u32>,
    pub edits: PreservedEdits,
}

pub struct AnalysisModule {
    pub module: Module,
    pub edits: PreservedEdits,
}

impl AnalysisModule {
    pub fn type_index(&self) -> TypeIndex {
        TypeIndex::collect_with(&self.module, Some(self.edits.raw()))
    }
}

fn dropped_annotation_value(opcode: u16, instruction: &[u32]) -> Option<u32> {
    use rspirv::spirv::Op;
    let op = opcode as u32;
    if op == Op::Decorate as u32 || op == Op::DecorateId as u32 || op == Op::DecorateString as u32 {
        instruction.get(2).copied()
    } else if op == Op::MemberDecorate as u32 || op == Op::MemberDecorateString as u32 {
        instruction.get(3).copied()
    } else {
        None
    }
}

fn is_annotation_opcode(opcode: u32) -> bool {
    use rspirv::spirv::Op;
    opcode == Op::Decorate as u32
        || opcode == Op::MemberDecorate as u32
        || opcode == Op::DecorationGroup as u32
        || opcode == Op::GroupDecorate as u32
        || opcode == Op::GroupMemberDecorate as u32
        || opcode == Op::DecorateId as u32
        || opcode == Op::DecorateString as u32
        || opcode == Op::MemberDecorateString as u32
}

fn is_pre_debug_opcode(opcode: u32) -> bool {
    use rspirv::spirv::Op;
    opcode == Op::Capability as u32
        || opcode == Op::Extension as u32
        || opcode == Op::ExtInstImport as u32
        || opcode == Op::MemoryModel as u32
        || opcode == Op::EntryPoint as u32
        || opcode == Op::ExecutionMode as u32
        || opcode == Op::ExecutionModeId as u32
}

fn is_debug_opcode(opcode: u32) -> bool {
    use rspirv::spirv::Op;
    opcode == Op::SourceContinued as u32
        || opcode == Op::Source as u32
        || opcode == Op::SourceExtension as u32
        || opcode == Op::Name as u32
        || opcode == Op::MemberName as u32
        || opcode == Op::String as u32
        || opcode == Op::Line as u32
        || opcode == Op::NoLine as u32
        || opcode == Op::ModuleProcessed as u32
}

fn sanitize_words(words: &[u32]) -> Option<SanitizedModule> {
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    let mut raw = Vec::new();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let header = words[cursor];
        let length = (header >> 16) as usize;
        let opcode = (header & 0xffff) as u16;
        if length == 0 || cursor + length > words.len() {
            return None;
        }
        raw.push((opcode, &words[cursor..cursor + length]));
        cursor += length;
    }
    let mut output = words[..5].to_vec();
    let mut edits = PreservedEdits::default();
    let mut bound = *output.get(3).unwrap_or(&0);
    let mut in_function = false;
    let mut rewritten = false;
    let mut encoded_float_types = HashMap::new();
    let mut placeholder_type = 0u32;
    for &(opcode, instruction) in &raw {
        if opcode == Op::TypeFloat as u16 && instruction.len() >= 3 {
            if instruction.len() == 4 {
                encoded_float_types.insert(instruction[1], instruction[2]);
            }
        } else if placeholder_type == 0
            && instruction.len() >= 2
            && matches!(
                opcode,
                value if value == Op::TypeVoid as u16
                    || value == Op::TypeBool as u16
                    || value == Op::TypeInt as u16
                    || value == Op::TypeFloat as u16
            )
        {
            placeholder_type = instruction[1];
        }
    }
    let has_encoded_constant = raw.iter().any(|&(opcode, instruction)| {
        matches!(opcode, 43 | 50)
            && instruction.len() >= 4
            && encoded_float_types.contains_key(&instruction[1])
    });
    let synthetic_constant_type = if has_encoded_constant {
        let id = bound;
        bound = bound.saturating_add(1);
        output[3] = bound;
        edits.synthetic_types.insert(id);
        id
    } else {
        0
    };
    let mut synthetic_emitted = synthetic_constant_type == 0;
    for (index, &(opcode, instruction)) in raw.iter().enumerate() {
        if !synthetic_emitted
            && !is_pre_debug_opcode(u32::from(opcode))
            && !is_debug_opcode(u32::from(opcode))
            && !is_annotation_opcode(u32::from(opcode))
        {
            output.extend_from_slice(&[
                code_in(3, Op::TypeFloat as u32),
                synthetic_constant_type,
                32,
            ]);
            synthetic_emitted = true;
        }
        if let Some(translation) = raw::translate_encoded_float_constant(
            opcode,
            instruction,
            &encoded_float_types,
            synthetic_constant_type,
        ) {
            rewritten = true;
            output.extend_from_slice(&translation.words);
            edits
                .raw
                .instructions
                .insert(translation.anchor, translation.instruction);
            output[3] = bound;
            continue;
        }
        if let Some(overlay) =
            raw::translate_known_overlay(opcode, instruction, &mut bound, placeholder_type)
        {
            rewritten = true;
            match overlay {
                Ok(translation) => {
                    output.extend_from_slice(&translation.words);
                    edits
                        .raw
                        .instructions
                        .insert(translation.anchor, translation.instruction);
                    output[3] = bound;
                }
                Err(()) => edits.fail(opcode),
            }
            continue;
        }
        let known = rspirv::grammar::INSTRUCTION_TABLE.lookup_opcode(u32::from(opcode));
        if known.is_some() {
            match rewrite_known(opcode, instruction) {
                KnownRewrite::Keep => output.extend_from_slice(instruction),
                KnownRewrite::Drop => {
                    rewritten = true;
                    if opcode as u32 == rspirv::spirv::Op::Capability as u32 {
                        if let Some(value) = instruction.get(1) {
                            edits.raw.mark_capability(*value);
                        }
                        edits.capabilities.push(instruction.to_vec());
                    } else if opcode as u32 == rspirv::spirv::Op::ExecutionMode as u32
                        || opcode as u32 == rspirv::spirv::Op::ExecutionModeId as u32
                    {
                        edits.execution_modes.push(instruction.to_vec());
                    } else if is_annotation_opcode(opcode as u32) {
                        let value = dropped_annotation_value(opcode, instruction).unwrap_or(0);
                        let target = instruction.get(1).copied().unwrap_or(0);
                        edits.dropped_annotation_targets.push((target, value));
                        edits.dropped_decorations = true;
                        edits.decorations.push(instruction.to_vec());
                    } else {
                        if in_function {
                            edits.altered_function = true;
                        } else {
                            edits.altered_semantics = true;
                        }
                        edits.fail(opcode);
                    }
                }
                KnownRewrite::Replace(replacement) => {
                    rewritten = true;
                    output.extend_from_slice(&replacement);
                    if opcode as u32 != rspirv::spirv::Op::Source as u32 {
                        edits.fail(opcode);
                    }
                }
            }
        } else if raw::is_managed(opcode) {
            rewritten = true;
            match raw::translate(opcode, instruction, &mut bound) {
                Some(Ok(translation)) => {
                    output.extend_from_slice(&translation.words);
                    if let Some((result_id, node)) = translation.result {
                        edits.raw.types.insert(result_id, node);
                    }
                    edits
                        .raw
                        .instructions
                        .insert(translation.anchor, translation.instruction);
                    output[3] = bound;
                }
                Some(Err(())) => {
                    edits.fail(opcode);
                }
                None => {
                    edits.fail(opcode);
                }
            }
        } else {
            rewritten = true;
            if in_function {
                edits.altered_function = true;
            } else {
                edits.altered_semantics = true;
            }
            edits.record(opcode);
            match unsupported_kind(opcode) {
                Some(UnsupportedKind::Result) => {
                    if let (Some(result_type), Some(result_id)) =
                        (instruction.get(1), instruction.get(2))
                    {
                        output.extend_from_slice(&[
                            code_in(3, rspirv::spirv::Op::Undef as u32),
                            *result_type,
                            *result_id,
                        ]);
                        edits.undef.insert(*result_id, instruction.to_vec());
                    } else {
                        edits.fail(opcode);
                    }
                }
                Some(UnsupportedKind::None) => {
                    if in_function {
                        let marker = bound;
                        bound = bound.saturating_add(1);
                        output[3] = bound;
                        output.extend_from_slice(&[
                            code_in(3, rspirv::spirv::Op::Undef as u32),
                            0,
                            marker,
                        ]);
                        edits.undef.insert(marker, instruction.to_vec());
                    } else {
                        edits.fail(opcode);
                    }
                }
                None => {
                    if in_function {
                        let next = raw.get(index + 1).map(|entry| entry.0);
                        let terminator = next.is_none()
                            || next == Some(rspirv::spirv::Op::FunctionEnd as u16)
                            || next == Some(rspirv::spirv::Op::Label as u16);
                        let replacement = if terminator {
                            rspirv::spirv::Op::Unreachable as u32
                        } else {
                            rspirv::spirv::Op::Nop as u32
                        };
                        output.push(code_in(1, replacement));
                    }
                    edits.fail(opcode);
                }
            }
        }
        if opcode == rspirv::spirv::Op::Function as u16 {
            in_function = true;
        } else if opcode == rspirv::spirv::Op::FunctionEnd as u16 {
            in_function = false;
        }
    }
    if !synthetic_emitted {
        return None;
    }
    rewritten.then_some(SanitizedModule {
        words: output,
        edits,
    })
}

fn normalize_for_loader(words: &[u32]) -> std::borrow::Cow<'_, [u32]> {
    use rspirv::spirv::Op;
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return std::borrow::Cow::Borrowed(words);
    }
    let mut output: Option<Vec<u32>> = None;
    let mut cursor = 5usize;
    let mut in_function = false;
    let function_opcode = Op::Function as u16;
    let function_end_opcode = Op::FunctionEnd as u16;
    let untyped_variable_opcode = Op::UntypedVariableKHR as u16;
    let variable_opcode = Op::Variable as u32;
    while cursor < words.len() {
        let header = words[cursor];
        let length = (header >> 16) as usize;
        let opcode = (header & 0xffff) as u16;
        if length == 0 || cursor + length > words.len() {
            return std::borrow::Cow::Borrowed(words);
        }
        if untyped_variable_opcode == opcode && !in_function {
            let out = output.get_or_insert_with(|| words[..cursor].to_vec());
            let kept = length.min(5);
            let new_header = ((kept as u32) << 16) | variable_opcode;
            out.push(new_header);
            out.extend_from_slice(&words[cursor + 1..cursor + kept]);
        } else if let Some(out) = output.as_mut() {
            out.extend_from_slice(&words[cursor..cursor + length]);
        }
        if opcode == function_opcode {
            in_function = true;
        } else if opcode == function_end_opcode {
            in_function = false;
        }
        cursor += length;
    }
    match output {
        Some(rewritten) => std::borrow::Cow::Owned(rewritten),
        None => std::borrow::Cow::Borrowed(words),
    }
}

pub fn load_compatible_module(words: &[u32]) -> Result<Module> {
    match load_module(&normalize_for_loader(words)) {
        Ok(module) => Ok(module),
        Err(original) => {
            let Some(sanitized) = sanitize_words(words) else {
                return Err(original);
            };
            load_module(&normalize_for_loader(&sanitized.words))
        }
    }
}

pub fn load_analysis_module(words: &[u32]) -> Result<AnalysisModule> {
    match load_module(&normalize_for_loader(words)) {
        Ok(module) => Ok(AnalysisModule {
            module,
            edits: PreservedEdits::default(),
        }),
        Err(original) => {
            let Some(sanitized) = sanitize_words(words) else {
                return Err(original);
            };
            let module = load_module(&normalize_for_loader(&sanitized.words))?;
            Ok(AnalysisModule {
                module,
                edits: sanitized.edits,
            })
        }
    }
}

fn restore_untyped_variables(
    mut words: Vec<u32>,
    untyped_pointer_types: &HashSet<u32>,
) -> Vec<u32> {
    if untyped_pointer_types.is_empty() || words.len() < 5 {
        return words;
    }
    let mut cursor = 5usize;
    let variable = Op::Variable as u16;
    let untyped = Op::UntypedVariableKHR as u16;
    while cursor + 1 < words.len() {
        let header = words[cursor];
        let length = (header >> 16) as usize;
        let opcode = (header & 0xffff) as u16;
        if length == 0 || cursor + length > words.len() {
            break;
        }
        if opcode == variable && length >= 4 && untyped_pointer_types.contains(&words[cursor + 1]) {
            words[cursor] = ((length as u32) << 16) | u32::from(untyped);
        }
        cursor += length;
    }
    words
}

fn restore_preserved(words: Vec<u32>, edits: &PreservedEdits) -> Vec<u32> {
    if !edits.has_any() || words.len() < 5 {
        return words;
    }
    use rspirv::spirv::Op;
    let mut instructions: Vec<Vec<u32>> = Vec::new();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let header = words[cursor];
        let length = (header >> 16) as usize;
        let opcode = (header & 0xffff) as u16;
        if length == 0 || cursor + length > words.len() {
            return words;
        }
        let instruction = &words[cursor..cursor + length];
        if opcode == Op::TypeFloat as u16
            && length >= 2
            && edits.synthetic_types.contains(&instruction[1])
        {
            cursor += length;
            continue;
        }
        let raw_instruction = if opcode == Op::TypeOpaque as u16 && length >= 2 {
            edits.raw.instruction(instruction[1])
        } else if matches!(
            opcode,
            op if op == Op::Undef as u16 || op == Op::CooperativeMatrixLoadKHR as u16
        ) && length >= 3
        {
            edits.raw.instruction(instruction[2])
        } else if opcode == Op::TypeFloat as u16 && length >= 2 {
            edits
                .raw
                .instruction(instruction[1])
                .filter(|raw| raw.opcode == Op::TypeFloat as u16)
        } else if (opcode == Op::Constant as u16 || opcode == Op::SpecConstant as u16)
            && length >= 3
        {
            edits
                .raw
                .instruction(instruction[2])
                .filter(|raw| raw.opcode == opcode)
        } else if opcode == Op::CooperativeVectorOuterProductAccumulateNV as u16 && length >= 5 {
            edits.raw.instruction(instruction[4])
        } else if opcode == Op::ReturnValue as u16 && length >= 2 {
            edits
                .raw
                .instruction(instruction[1])
                .filter(|raw| raw.opcode == crate::raw::OP_ABORT_KHR)
        } else {
            None
        };
        if let Some(raw) = raw_instruction {
            instructions.push(raw.words.clone());
            cursor += length;
            continue;
        }
        if opcode == Op::Undef as u16
            && length >= 3
            && let Some(raw) = edits.undef.get(&instruction[2])
        {
            instructions.push(raw.clone());
            cursor += length;
            continue;
        }
        if opcode == Op::TypeOpaque as u16
            && length >= 2
            && let Some(raw) = edits.opaque_types.get(&instruction[1])
        {
            instructions.push(raw.clone());
            cursor += length;
            continue;
        }
        instructions.push(instruction.to_vec());
        cursor += length;
    }
    let total = instructions.len();
    let mut exec_insert = 0usize;
    for (index, instruction) in instructions.iter().enumerate() {
        let opcode = instruction[0] & 0xffff;
        if is_pre_debug_opcode(opcode) {
            exec_insert = index + 1;
        }
    }
    let decor_insert = instructions
        .iter()
        .rposition(|instruction| is_annotation_opcode(instruction[0] & 0xffff))
        .map(|index| index + 1)
        .unwrap_or_else(|| {
            instructions
                .iter()
                .enumerate()
                .skip(exec_insert)
                .find(|(_, instruction)| {
                    let opcode = instruction[0] & 0xffff;
                    !is_debug_opcode(opcode) && !is_annotation_opcode(opcode)
                })
                .map(|(index, _)| index)
                .unwrap_or(total)
        });
    let mut ordered: Vec<Vec<u32>> = Vec::with_capacity(total + 8);
    for (index, instruction) in instructions.into_iter().enumerate() {
        if index == exec_insert {
            ordered.extend(edits.execution_modes.iter().cloned());
        }
        if index == decor_insert {
            ordered.extend(edits.decorations.iter().cloned());
        }
        ordered.push(instruction);
    }
    if exec_insert == total {
        ordered.extend(edits.execution_modes.iter().cloned());
        if decor_insert == total {
            ordered.extend(edits.decorations.iter().cloned());
        }
    } else if decor_insert == total {
        ordered.extend(edits.decorations.iter().cloned());
    }
    let mut restored = Vec::with_capacity(words.len() + 16);
    restored.extend_from_slice(&words[..5]);
    restored.extend(edits.capabilities.iter().flatten().copied());
    for instruction in ordered {
        restored.extend_from_slice(&instruction);
    }
    restored
}

pub fn load_module(words: &[u32]) -> Result<Module> {
    if words.is_empty() {
        return Err(Error::Empty);
    }
    let mut consumer = ModuleLoader::default();
    rspirv::binary::parse_words(words, &mut consumer)
        .map_err(|error| Error::Parse(error.to_string()))?;
    let mut module = consumer.loader.module();
    module.execution_modes.extend(consumer.execution_mode_ids);
    Ok(module)
}

fn native_fp_encoding(encoding: FloatEncoding) -> Option<rspirv::spirv::FPEncoding> {
    use rspirv::spirv::FPEncoding;
    Some(match encoding {
        FloatEncoding::Ieee => return None,
        FloatEncoding::BFloat16 => FPEncoding::BFloat16KHR,
        FloatEncoding::Float8E4M3 => FPEncoding::Float8E4M3EXT,
        FloatEncoding::Float8E5M2 => FPEncoding::Float8E5M2EXT,
        FloatEncoding::Float6E2M3
        | FloatEncoding::Float6E3M2
        | FloatEncoding::Float4E2M1
        | FloatEncoding::Float8E8M0
        | FloatEncoding::MxInt8 => return None,
    })
}

pub struct EditModule {
    pub module: Module,
    next: u32,
    preserved: PreservedEdits,
}

impl EditModule {
    pub fn parse(words: &[u32]) -> Result<Self> {
        let (module, preserved) = match load_module(&normalize_for_loader(words)) {
            Ok(module) => (module, PreservedEdits::default()),
            Err(original) => {
                let Some(sanitized) = sanitize_words(words) else {
                    return Err(original);
                };
                if !sanitized.edits.complete {
                    return Err(Error::UnpreservedInstruction {
                        opcode: u32::from(sanitized.edits.unpreservable_opcode.unwrap_or(0)),
                    });
                }
                let module = load_module(&normalize_for_loader(&sanitized.words))?;
                (module, sanitized.edits)
            }
        };
        let next = module
            .header
            .as_ref()
            .map(|header| header.bound)
            .unwrap_or(1);
        Ok(Self {
            module,
            next,
            preserved,
        })
    }

    pub fn assemble(mut self) -> Vec<u32> {
        if let Some(header) = self.module.header.as_mut() {
            header.bound = header.bound.max(self.next);
        }
        let untyped_pointer_types: HashSet<u32> = self
            .module
            .types_global_values
            .iter()
            .filter(|instruction| instruction.class.opcode == Op::TypeUntypedPointerKHR)
            .filter_map(|instruction| instruction.result_id)
            .collect();
        let mut words: Vec<u32> = Vec::new();
        if let Some(header) = &self.module.header {
            header.assemble_into(&mut words);
        }
        for inst in self.module.global_inst_iter() {
            inst.assemble_into(&mut words);
        }
        for fun in &self.module.functions {
            fun.assemble_into(&mut words);
        }
        restore_untyped_variables(
            restore_preserved(words, &self.preserved),
            &untyped_pointer_types,
        )
    }

    pub fn preserved(&self) -> &PreservedEdits {
        &self.preserved
    }

    pub fn type_index(&self) -> TypeIndex {
        TypeIndex::collect_with(&self.module, Some(self.preserved.raw()))
    }

    pub(crate) fn raw_text(&self, instruction: &Instruction) -> Option<String> {
        let raw = self.preserved.raw();
        let recorded = match instruction.class.opcode {
            Op::Undef | Op::CooperativeMatrixLoadKHR => raw.instruction(instruction.result_id?)?,
            Op::CooperativeVectorOuterProductAccumulateNV => {
                let marker = instruction
                    .operands
                    .get(3)
                    .and_then(|operand| match operand {
                        Operand::IdRef(id) => Some(*id),
                        _ => None,
                    })?;
                raw.instruction(marker)?
            }
            _ => return None,
        };
        Some(crate::raw::text(recorded))
    }

    pub fn fresh_id(&mut self) -> Word {
        let id = self.next;
        self.next += 1;
        id
    }

    pub fn reserve_ids(&mut self, next: Word) {
        self.next = self.next.max(next);
    }

    pub fn intern(
        &mut self,
        opcode: Op,
        result_type: Option<Word>,
        operands: Vec<Operand>,
    ) -> Word {
        let needle = Instruction::new(opcode, result_type, None, operands.clone());
        let mut matches = Vec::new();
        for instruction in &self.module.types_global_values {
            if instruction.class.opcode != opcode {
                continue;
            }
            if instruction.result_type != result_type || instruction.operands != needle.operands {
                continue;
            }
            if let Some(result_id) = instruction.result_id {
                matches.push(result_id);
            }
        }
        if let Some(existing) = matches.first() {
            return *existing;
        }
        let id = self.fresh_id();
        let instruction = Instruction::new(opcode, result_type, Some(id), operands);
        self.module.types_global_values.push(instruction);
        id
    }

    pub fn type_int(&mut self, width: u32, signed: bool) -> Word {
        self.intern(
            Op::TypeInt,
            None,
            vec![
                Operand::LiteralBit32(width),
                Operand::LiteralBit32(signed as u32),
            ],
        )
    }

    pub fn type_float(&mut self, width: u32) -> Word {
        self.intern(Op::TypeFloat, None, vec![Operand::LiteralBit32(width)])
    }

    pub fn type_float_encoding(&mut self, width: u32, encoding: FloatEncoding) -> Word {
        if encoding == FloatEncoding::Ieee {
            return self.type_float(width);
        }
        for instruction in &self.module.types_global_values {
            if instruction.class.opcode != Op::TypeFloat {
                continue;
            }
            let Some(result_id) = instruction.result_id else {
                continue;
            };
            let matches = if let Some(native) = native_fp_encoding(encoding) {
                instruction.operands.as_slice()
                    == [Operand::LiteralBit32(width), Operand::FPEncoding(native)]
            } else {
                self.preserved
                    .raw
                    .instruction(result_id)
                    .is_some_and(|raw| {
                        raw.opcode == Op::TypeFloat as u16
                            && raw.words.len() == 4
                            && raw.words[2] == width
                            && FloatEncoding::from_spirv(raw.words[3]) == Some(encoding)
                    })
            };
            if matches {
                return result_id;
            }
        }
        let id = self.fresh_id();
        if let Some(native) = native_fp_encoding(encoding) {
            self.module.types_global_values.push(Instruction::new(
                Op::TypeFloat,
                None,
                Some(id),
                vec![Operand::LiteralBit32(width), Operand::FPEncoding(native)],
            ));
        } else {
            self.module.types_global_values.push(Instruction::new(
                Op::TypeFloat,
                None,
                Some(id),
                vec![Operand::LiteralBit32(32)],
            ));
            let encoding = encoding
                .spirv()
                .expect("encoded float has a SPIR-V encoding value");
            self.preserved.raw.instructions.insert(
                id,
                RawInstruction {
                    opcode: Op::TypeFloat as u16,
                    words: vec![((4u32) << 16) | Op::TypeFloat as u32, id, width, encoding],
                },
            );
        }
        id
    }

    pub fn type_bool(&mut self) -> Word {
        self.intern(Op::TypeBool, None, vec![])
    }

    pub fn type_vector(&mut self, component: Word, count: u32) -> Word {
        self.intern(
            Op::TypeVector,
            None,
            vec![Operand::IdRef(component), Operand::LiteralBit32(count)],
        )
    }

    pub fn type_array(&mut self, element: Word, length: Word) -> Word {
        self.intern(
            Op::TypeArray,
            None,
            vec![Operand::IdRef(element), Operand::IdRef(length)],
        )
    }

    pub fn type_struct(&mut self, members: &[Word]) -> Word {
        self.intern(
            Op::TypeStruct,
            None,
            members
                .iter()
                .map(|member| Operand::IdRef(*member))
                .collect(),
        )
    }

    pub fn fresh_array(&mut self, element: Word, length: Word) -> Word {
        let id = self.fresh_id();
        self.module.types_global_values.push(Instruction::new(
            Op::TypeArray,
            None,
            Some(id),
            vec![Operand::IdRef(element), Operand::IdRef(length)],
        ));
        id
    }

    pub fn fresh_struct(&mut self, members: &[Word]) -> Word {
        let id = self.fresh_id();
        self.module.types_global_values.push(Instruction::new(
            Op::TypeStruct,
            None,
            Some(id),
            members
                .iter()
                .map(|member| Operand::IdRef(*member))
                .collect(),
        ));
        id
    }

    pub fn type_pointer(&mut self, storage: StorageClass, pointee: Word) -> Word {
        self.intern(
            Op::TypePointer,
            None,
            vec![Operand::StorageClass(storage), Operand::IdRef(pointee)],
        )
    }

    pub fn constant_u32(&mut self, value: u32) -> Word {
        let uint = self.type_int(32, false);
        self.intern(Op::Constant, Some(uint), vec![Operand::LiteralBit32(value)])
    }

    pub fn constant_f32(&mut self, value: f32) -> Word {
        let float = self.type_float(32);
        self.intern(
            Op::Constant,
            Some(float),
            vec![Operand::LiteralBit32(value.to_bits())],
        )
    }

    pub fn constant_u64(&mut self, value: u64) -> Word {
        let ulong = self.type_int(64, false);
        self.intern(
            Op::Constant,
            Some(ulong),
            vec![Operand::LiteralBit64(value)],
        )
    }

    pub fn constant_bool(&mut self, value: bool) -> Word {
        let boolean = self.type_bool();
        self.intern(
            if value {
                Op::ConstantTrue
            } else {
                Op::ConstantFalse
            },
            Some(boolean),
            vec![],
        )
    }

    pub fn add_decoration(
        &mut self,
        target: Word,
        decoration: Decoration,
        parameters: Vec<Operand>,
    ) {
        let mut operands = vec![Operand::IdRef(target), Operand::Decoration(decoration)];
        operands.extend(parameters);
        self.module
            .annotations
            .push(Instruction::new(Op::Decorate, None, None, operands));
    }

    pub fn add_member_decoration(
        &mut self,
        structure: Word,
        member: u32,
        decoration: Decoration,
        parameters: Vec<Operand>,
    ) {
        let mut operands = vec![
            Operand::IdRef(structure),
            Operand::LiteralBit32(member),
            Operand::Decoration(decoration),
        ];
        operands.extend(parameters);
        self.module
            .annotations
            .push(Instruction::new(Op::MemberDecorate, None, None, operands));
    }

    pub fn add_global_variable(&mut self, pointer_type: Word, storage: StorageClass) -> Word {
        let id = self.fresh_id();
        self.module.types_global_values.push(Instruction::new(
            Op::Variable,
            Some(pointer_type),
            Some(id),
            vec![Operand::StorageClass(storage)],
        ));
        id
    }

    pub fn has_capability(&self, capability: Capability) -> bool {
        self.module.capabilities.iter().any(|instruction| {
            matches!(
                instruction.operands.first(),
                Some(Operand::Capability(existing)) if *existing == capability
            )
        })
    }

    pub fn add_capability(&mut self, capability: Capability) {
        if self.has_capability(capability) {
            return;
        }
        self.module.capabilities.push(Instruction::new(
            Op::Capability,
            None,
            None,
            vec![Operand::Capability(capability)],
        ));
    }

    pub fn has_extension(&self, extension: &str) -> bool {
        self.module.extensions.iter().any(|instruction| {
            matches!(
                instruction.operands.first(),
                Some(Operand::LiteralString(existing)) if existing == extension
            )
        })
    }

    pub fn add_extension(&mut self, extension: &str) {
        if self.has_extension(extension) {
            return;
        }
        self.module.extensions.push(Instruction::new(
            Op::Extension,
            None,
            None,
            vec![Operand::LiteralString(extension.to_owned())],
        ));
    }

    pub fn set_addressing_model(&mut self, addressing: rspirv::spirv::AddressingModel) {
        if let Some(memory_model) = self.module.memory_model.as_mut()
            && let Some(first) = memory_model.operands.first_mut()
        {
            *first = Operand::AddressingModel(addressing);
        }
    }

    pub fn entry_point_interface_mut(&mut self, entry_function: Word) -> Option<&mut Vec<Operand>> {
        self.module
            .entry_points
            .iter_mut()
            .find(|instruction| {
                matches!(
                    instruction.operands.get(1),
                    Some(Operand::IdRef(id)) if *id == entry_function
                )
            })
            .map(|instruction| &mut instruction.operands)
    }

    pub fn version_at_least(&self, major: u32, minor: u32) -> bool {
        let wanted = (major << 16) | (minor << 8);
        self.module
            .header
            .as_ref()
            .is_some_and(|header| header.version >= wanted)
    }

    pub fn append_entry_point_interface(&mut self, entry_function: Word, variable: Word) {
        if let Some(operands) = self.entry_point_interface_mut(entry_function)
            && !operands
                .iter()
                .any(|operand| matches!(operand, Operand::IdRef(id) if *id == variable))
        {
            operands.push(Operand::IdRef(variable));
        }
    }
}

#[derive(Default)]
pub struct Insertions {
    before: HashMap<(usize, usize, usize), Vec<Instruction>>,
    after: HashMap<(usize, usize, usize), Vec<Instruction>>,
}

impl Insertions {
    pub fn before(
        &mut self,
        function: usize,
        block: usize,
        instruction: usize,
        instructions: Vec<Instruction>,
    ) {
        self.before
            .entry((function, block, instruction))
            .or_default()
            .extend(instructions);
    }

    pub fn after(
        &mut self,
        function: usize,
        block: usize,
        instruction: usize,
        instructions: Vec<Instruction>,
    ) {
        self.after
            .entry((function, block, instruction))
            .or_default()
            .extend(instructions);
    }
}

pub fn apply_insertions(module: &mut Module, insertions: Insertions) {
    for (function_index, function) in module.functions.iter_mut().enumerate() {
        for (block_index, block) in function.blocks.iter_mut().enumerate() {
            let needs_rebuild = (0..block.instructions.len()).any(|instruction_index| {
                insertions
                    .before
                    .contains_key(&(function_index, block_index, instruction_index))
                    || insertions.after.contains_key(&(
                        function_index,
                        block_index,
                        instruction_index,
                    ))
            });
            if !needs_rebuild {
                continue;
            }
            let mut rebuilt = Vec::with_capacity(block.instructions.len());
            for (instruction_index, instruction) in
                block.instructions.drain(..).enumerate().collect::<Vec<_>>()
            {
                if let Some(before) =
                    insertions
                        .before
                        .get(&(function_index, block_index, instruction_index))
                {
                    rebuilt.extend(before.iter().cloned());
                }
                rebuilt.push(instruction);
                if let Some(after) =
                    insertions
                        .after
                        .get(&(function_index, block_index, instruction_index))
                {
                    rebuilt.extend(after.iter().cloned());
                }
            }
            block.instructions = rebuilt;
        }
    }
}

pub fn load_uint_builtin(
    edit: &mut EditModule,
    types: &TypeIndex,
    out: &mut Vec<Instruction>,
    variable: Word,
    uint: Word,
) -> Result<Word> {
    let pointee = types.variable_pointee(variable).unwrap_or(uint);
    let value = edit.fresh_id();
    out.push(inst(
        Op::Load,
        Some(pointee),
        Some(value),
        vec![Operand::IdRef(variable)],
    ));
    if pointee == uint {
        return Ok(value);
    }
    match types.node(pointee) {
        Some(TypeNode::Int {
            width: 32,
            signed: false,
        }) => Ok(value),
        Some(TypeNode::Int {
            width: 32,
            signed: true,
        }) => {
            let converted = edit.fresh_id();
            out.push(inst(
                Op::Bitcast,
                Some(uint),
                Some(converted),
                vec![Operand::IdRef(value)],
            ));
            Ok(converted)
        }
        _ => Err(Error::UnmirrorableType { type_id: pointee }),
    }
}

pub fn inst(
    opcode: Op,
    result_type: Option<Word>,
    result_id: Option<Word>,
    operands: Vec<Operand>,
) -> Instruction {
    Instruction::new(opcode, result_type, result_id, operands)
}

pub const DEFAULT_INSTRUMENT_SPEC_ID: u32 = 63;

pub fn prepare_physical_module(edit: &mut EditModule) {
    edit.add_capability(Capability::PhysicalStorageBufferAddresses);
    edit.add_capability(Capability::Int64);
    edit.add_extension("SPV_KHR_physical_storage_buffer");
    edit.set_addressing_model(AddressingModel::PhysicalStorageBuffer64);
}

pub fn emit_address_spec_constant(edit: &mut EditModule, spec_id: u32) -> Word {
    let ulong = edit.type_int(64, false);
    let id = edit.fresh_id();
    edit.module.types_global_values.push(inst(
        Op::SpecConstant,
        Some(ulong),
        Some(id),
        vec![Operand::LiteralBit64(0)],
    ));
    edit.add_decoration(id, Decoration::SpecId, vec![Operand::LiteralBit32(spec_id)]);
    id
}

pub fn emit_u32_spec_constant(edit: &mut EditModule, spec_id: u32, value: u32) -> Word {
    let uint = edit.type_int(32, false);
    let id = edit.fresh_id();
    edit.module.types_global_values.push(inst(
        Op::SpecConstant,
        Some(uint),
        Some(id),
        vec![Operand::LiteralBit32(value)],
    ));
    edit.add_decoration(id, Decoration::SpecId, vec![Operand::LiteralBit32(spec_id)]);
    id
}

fn used_spec_ids(edit: &EditModule) -> std::collections::HashSet<u32> {
    edit.module
        .annotations
        .iter()
        .filter_map(|instruction| {
            if instruction.class.opcode != Op::Decorate {
                return None;
            }
            let [
                _,
                Operand::Decoration(Decoration::SpecId),
                Operand::LiteralBit32(id),
            ] = instruction.operands.as_slice()
            else {
                return None;
            };
            Some(*id)
        })
        .collect()
}

pub fn resolve_instrument_spec_id_after(edit: &EditModule, spec_id: u32) -> u32 {
    let used = used_spec_ids(edit);
    let mut candidate = spec_id.wrapping_add(1);
    while used.contains(&candidate) {
        candidate = candidate.wrapping_add(1);
    }
    candidate
}

pub fn resolve_instrument_spec_id(edit: &EditModule, requested: Option<u32>) -> Result<u32> {
    let used = used_spec_ids(edit);
    match requested {
        Some(spec_id) => {
            if used.contains(&spec_id) {
                return Err(Error::SpecIdConflict { spec_id });
            }
            Ok(spec_id)
        }
        None => {
            let mut candidate = DEFAULT_INSTRUMENT_SPEC_ID;
            while used.contains(&candidate) {
                candidate += 1;
            }
            Ok(candidate)
        }
    }
}
