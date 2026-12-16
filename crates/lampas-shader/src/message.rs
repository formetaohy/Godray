use std::collections::{HashMap, HashSet};

use rspirv::dr::{Block, Function, Instruction, Module, Operand};
use rspirv::spirv::{
    BuiltIn, Decoration, ExecutionModel, MemoryAccess, MemorySemantics, Op, Scope,
    SelectionControl, StorageClass, Word,
};

use crate::error::{Error, Result};
use crate::reflect::ShaderStage;
use crate::rewrite::{
    DecorationIndex, EditModule, TypeIndex, TypeNode, emit_address_spec_constant, inst,
    prepare_physical_module, resolve_instrument_spec_id,
};
use crate::trace::{ScalarKind, ScalarValue};

pub const HEADER_BYTES: u32 = 16;
pub const RECORD_BYTES: u32 = 256;
pub const RECORD_WORDS: u32 = RECORD_BYTES / 4;
pub const PREFIX_WORDS: u32 = 5;
pub const MAX_CAPACITY: u32 = 1 << 16;
const MAX_PAYLOAD_WORDS: u32 = RECORD_WORDS - PREFIX_WORDS;
const DEBUG_PRINTF_SET: &str = "NonSemantic.DebugPrintf";
const DEBUG_PRINTF_INSTRUCTION: u32 = 1;
const SITE_WORD: u32 = 0;
const INVOCATION_WORD: u32 = 1;
const ARGUMENT_WORD: u32 = PREFIX_WORDS;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MessageInvocation {
    Vertex { vertex: u32, instance: u32 },
    TessellationControl { patch: u32, vertex: u32 },
    TessellationEvaluation { patch: u32, coord: [f32; 3] },
    Geometry { primitive: u32, invocation: u32 },
    Fragment { x: f32, y: f32 },
    Global { x: u32, y: u32, z: u32 },
    Ray { x: u32, y: u32, z: u32 },
}

impl MessageInvocation {
    pub fn describe(self) -> String {
        match self {
            Self::Vertex { vertex, instance } => {
                format!("vertex {vertex} instance {instance}")
            }
            Self::TessellationControl { patch, vertex } => {
                format!("patch {patch} vertex {vertex}")
            }
            Self::TessellationEvaluation { patch, coord } => {
                format!(
                    "patch {patch} tess {}, {}, {}",
                    coord[0], coord[1], coord[2]
                )
            }
            Self::Geometry {
                primitive,
                invocation,
            } => format!("primitive {primitive} invocation {invocation}"),
            Self::Fragment { x, y } => format!("pixel {},{}", x.floor() as i64, y.floor() as i64),
            Self::Global { x, y, z } | Self::Ray { x, y, z } => {
                format!("global {x},{y},{z}")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageArgument {
    pub kind: ScalarKind,
    pub components: u32,
}

impl MessageArgument {
    pub const fn words(self) -> u32 {
        self.kind.words() * self.components
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageSite {
    pub site: u32,
    pub stage: ShaderStage,
    pub format: String,
    pub arguments: Vec<MessageArgument>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MessageArgumentValue {
    pub kind: ScalarKind,
    pub values: Vec<ScalarValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub site: u32,
    pub stage: ShaderStage,
    pub invocation: MessageInvocation,
    pub text: String,
}

pub struct Instrumented {
    pub spirv: Vec<u32>,
    pub sites: Vec<MessageSite>,
    pub spec_id: u32,
}

#[derive(Clone, Copy)]
struct ScalarInfo {
    kind: ScalarKind,
    components: u32,
    component_type: Word,
}

impl ScalarInfo {
    const fn words(self) -> u32 {
        self.kind.words() * self.components
    }
}

#[derive(Clone, Copy)]
enum ArgumentEncoding {
    Scalar(ScalarInfo),
    Pointer,
}

impl ArgumentEncoding {
    const fn words(self) -> u32 {
        match self {
            Self::Scalar(info) => info.words(),
            Self::Pointer => 2,
        }
    }

    fn metadata(self) -> MessageArgument {
        match self {
            Self::Scalar(info) => MessageArgument {
                kind: info.kind,
                components: info.components,
            },
            Self::Pointer => MessageArgument {
                kind: ScalarKind::Uint64,
                components: 1,
            },
        }
    }
}

struct RawSite {
    function: usize,
    block: usize,
    instruction: usize,
    site: MessageSite,
    args: Vec<Word>,
    encodings: Vec<ArgumentEncoding>,
}

fn scalar_info(types: &TypeIndex, type_id: Word) -> Option<ScalarInfo> {
    let (kind, component_type) = match types.node(type_id)? {
        TypeNode::Bool => (ScalarKind::Bool, type_id),
        TypeNode::Int {
            width: 32,
            signed: true,
        } => (ScalarKind::Int32, type_id),
        TypeNode::Int {
            width: 32,
            signed: false,
        } => (ScalarKind::Uint32, type_id),
        TypeNode::Float { width: 32 } => (ScalarKind::Float32, type_id),
        TypeNode::Int {
            width: 64,
            signed: true,
        } => (ScalarKind::Int64, type_id),
        TypeNode::Int {
            width: 64,
            signed: false,
        } => (ScalarKind::Uint64, type_id),
        TypeNode::Float { width: 64 } => (ScalarKind::Float64, type_id),
        TypeNode::Vector { component, count } => {
            let inner = scalar_info(types, *component)?;
            if inner.components != 1 {
                return None;
            }
            return Some(ScalarInfo {
                kind: inner.kind,
                components: *count,
                component_type: *component,
            });
        }
        _ => return None,
    };
    Some(ScalarInfo {
        kind,
        components: 1,
        component_type,
    })
}

fn argument_encoding(types: &TypeIndex, type_id: Word) -> Option<ArgumentEncoding> {
    if let Some(TypeNode::Pointer {
        storage: StorageClass::PhysicalStorageBuffer,
        ..
    }) = types.node(type_id)
    {
        return Some(ArgumentEncoding::Pointer);
    }
    scalar_info(types, type_id).map(ArgumentEncoding::Scalar)
}

fn value_types(module: &Module) -> HashMap<Word, Word> {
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

fn collect_sites(
    module: &Module,
    types: &TypeIndex,
    stage: ShaderStage,
    site_base: u32,
) -> Result<Vec<RawSite>> {
    let mut printf_sets = HashSet::new();
    for instruction in &module.ext_inst_imports {
        if instruction.class.opcode != Op::ExtInstImport {
            continue;
        }
        if let (Some(result_id), [Operand::LiteralString(name)]) =
            (instruction.result_id, instruction.operands.as_slice())
            && name == DEBUG_PRINTF_SET
        {
            printf_sets.insert(result_id);
        }
    }
    if printf_sets.is_empty() {
        return Ok(Vec::new());
    }
    let mut strings = HashMap::new();
    for instruction in &module.debug_string_source {
        if instruction.class.opcode != Op::String {
            continue;
        }
        if let (Some(result_id), [Operand::LiteralString(text)]) =
            (instruction.result_id, instruction.operands.as_slice())
        {
            strings.insert(result_id, text.clone());
        }
    }
    let values = value_types(module);
    let mut sites = Vec::new();
    for (function_index, function) in module.functions.iter().enumerate() {
        for (block_index, block) in function.blocks.iter().enumerate() {
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                if instruction.class.opcode != Op::ExtInst {
                    continue;
                }
                let [
                    Operand::IdRef(set),
                    Operand::LiteralExtInstInteger(op),
                    Operand::IdRef(format_id),
                    rest @ ..,
                ] = instruction.operands.as_slice()
                else {
                    continue;
                };
                if !printf_sets.contains(set) || *op != DEBUG_PRINTF_INSTRUCTION {
                    continue;
                }
                let format = strings.get(format_id).ok_or_else(|| {
                    Error::MessageFormat(format!(
                        "debug printf format id %{format_id} is not an OpString"
                    ))
                })?;
                let mut arguments = Vec::new();
                let mut args = Vec::new();
                let mut encodings = Vec::new();
                let mut words = 0u32;
                for operand in rest {
                    let Operand::IdRef(arg_id) = operand else {
                        return Err(Error::MessageFormat(
                            "debug printf operand is not an id".to_owned(),
                        ));
                    };
                    let type_id = *values.get(arg_id).ok_or_else(|| {
                        Error::MessageFormat(format!(
                            "debug printf argument %{arg_id} has no result type"
                        ))
                    })?;
                    let encoding = argument_encoding(types, type_id).ok_or_else(|| {
                        Error::MessageUnsupported(format!(
                            "debug printf argument %{arg_id} has type %{type_id}"
                        ))
                    })?;
                    words = words.saturating_add(encoding.words());
                    args.push(*arg_id);
                    encodings.push(encoding);
                    arguments.push(encoding.metadata());
                }
                if words > MAX_PAYLOAD_WORDS {
                    return Err(Error::MessageUnsupported(format!(
                        "debug printf call carries {words} payload words, above the {MAX_PAYLOAD_WORDS} word record limit"
                    )));
                }
                sites.push(RawSite {
                    function: function_index,
                    block: block_index,
                    instruction: instruction_index,
                    site: MessageSite {
                        site: site_base + sites.len() as u32,
                        stage,
                        format: format.clone(),
                        arguments,
                    },
                    args,
                    encodings,
                });
            }
        }
    }
    Ok(sites)
}

fn execution_models(stage: ShaderStage) -> &'static [ExecutionModel] {
    match stage {
        ShaderStage::Vertex => &[ExecutionModel::Vertex],
        ShaderStage::TessellationControl => &[ExecutionModel::TessellationControl],
        ShaderStage::TessellationEvaluation => &[ExecutionModel::TessellationEvaluation],
        ShaderStage::Geometry => &[ExecutionModel::Geometry],
        ShaderStage::Fragment => &[ExecutionModel::Fragment],
        ShaderStage::Compute => &[ExecutionModel::GLCompute],
        ShaderStage::Task => &[ExecutionModel::TaskNV, ExecutionModel::TaskEXT],
        ShaderStage::Mesh => &[ExecutionModel::MeshNV, ExecutionModel::MeshEXT],
        ShaderStage::Object | ShaderStage::Tile => &[],
        ShaderStage::RayGeneration => &[ExecutionModel::RayGenerationKHR],
        ShaderStage::Intersection => &[ExecutionModel::IntersectionKHR],
        ShaderStage::AnyHit => &[ExecutionModel::AnyHitKHR],
        ShaderStage::ClosestHit => &[ExecutionModel::ClosestHitKHR],
        ShaderStage::Miss => &[ExecutionModel::MissKHR],
        ShaderStage::Callable => &[ExecutionModel::CallableKHR],
    }
}

fn find_entry(edit: &EditModule, stage: ShaderStage) -> Result<Word> {
    let models = execution_models(stage);
    edit.module
        .entry_points
        .iter()
        .find_map(|instruction| match instruction.operands.as_slice() {
            [Operand::ExecutionModel(model), Operand::IdRef(function), ..]
                if models.contains(model) =>
            {
                Some(*function)
            }
            _ => None,
        })
        .ok_or(Error::NoStageEntry {
            stage: stage.name(),
        })
}

fn register_type(types: &mut TypeIndex, id: Word, node: TypeNode) {
    types.nodes.entry(id).or_insert(node);
}

struct Emitter {
    edit: EditModule,
    types: TypeIndex,
    decorations: DecorationIndex,
    entry: Word,
    base: Word,
    stage: ShaderStage,
    builtins: HashMap<BuiltIn, (Word, Word)>,
    uint: Word,
    ulong: Word,
    boolean: Word,
    phys_ptr: Word,
    zero: Word,
    one: Word,
    capacity: Word,
    record_bytes: Word,
    header_bytes: Word,
    scope: Word,
    semantics: Word,
}

impl Emitter {
    fn new(
        mut edit: EditModule,
        mut types: TypeIndex,
        decorations: DecorationIndex,
        entry: Word,
        base: Word,
        stage: ShaderStage,
        capacity: u32,
    ) -> Self {
        let uint = edit.type_int(32, false);
        let ulong = edit.type_int(64, false);
        let boolean = edit.type_bool();
        register_type(
            &mut types,
            uint,
            TypeNode::Int {
                width: 32,
                signed: false,
            },
        );
        register_type(
            &mut types,
            ulong,
            TypeNode::Int {
                width: 64,
                signed: false,
            },
        );
        register_type(&mut types, boolean, TypeNode::Bool);
        let phys_ptr = edit.type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        register_type(
            &mut types,
            phys_ptr,
            TypeNode::Pointer {
                storage: StorageClass::PhysicalStorageBuffer,
                pointee: uint,
            },
        );
        let zero = edit.constant_u32(0);
        let one = edit.constant_u32(1);
        let capacity = edit.constant_u32(capacity);
        let record_bytes = edit.constant_u32(RECORD_BYTES);
        let header_bytes = edit.constant_u32(HEADER_BYTES);
        let scope = edit.constant_u32(Scope::Device as u32);
        let semantics = edit.constant_u32(MemorySemantics::RELAXED.bits());
        Self {
            edit,
            types,
            decorations,
            entry,
            base,
            stage,
            builtins: HashMap::new(),
            uint,
            ulong,
            boolean,
            phys_ptr,
            zero,
            one,
            capacity,
            record_bytes,
            header_bytes,
            scope,
            semantics,
        }
    }

    fn into_edit(self) -> EditModule {
        self.edit
    }

    fn append(
        &mut self,
        out: &mut Vec<Instruction>,
        opcode: Op,
        result_type: Word,
        operands: Vec<Operand>,
    ) -> Word {
        let id = self.edit.fresh_id();
        out.push(inst(opcode, Some(result_type), Some(id), operands));
        id
    }

    fn acquire_builtin(&mut self, builtin: BuiltIn) -> Result<(Word, Word)> {
        if let Some(pair) = self.builtins.get(&builtin) {
            return Ok(*pair);
        }
        for (variable, (pointer_type, storage)) in &self.types.variables {
            if *storage != StorageClass::Input
                || self.decorations.built_in(*variable) != Some(builtin)
            {
                continue;
            }
            let pointee = self.types.pointee(*pointer_type).ok_or(Error::TraceInput {
                variable: *variable,
            })?;
            let pair = (*variable, pointee);
            self.builtins.insert(builtin, pair);
            return Ok(pair);
        }
        let pointee = match builtin {
            BuiltIn::FragCoord => {
                let float = self.edit.type_float(32);
                register_type(&mut self.types, float, TypeNode::Float { width: 32 });
                let vector = self.edit.type_vector(float, 4);
                register_type(
                    &mut self.types,
                    vector,
                    TypeNode::Vector {
                        component: float,
                        count: 4,
                    },
                );
                vector
            }
            BuiltIn::TessCoord => {
                let float = self.edit.type_float(32);
                register_type(&mut self.types, float, TypeNode::Float { width: 32 });
                let vector = self.edit.type_vector(float, 3);
                register_type(
                    &mut self.types,
                    vector,
                    TypeNode::Vector {
                        component: float,
                        count: 3,
                    },
                );
                vector
            }
            BuiltIn::GlobalInvocationId | BuiltIn::LaunchIdKHR => {
                let uint = self.edit.type_int(32, false);
                register_type(
                    &mut self.types,
                    uint,
                    TypeNode::Int {
                        width: 32,
                        signed: false,
                    },
                );
                let vector = self.edit.type_vector(uint, 3);
                register_type(
                    &mut self.types,
                    vector,
                    TypeNode::Vector {
                        component: uint,
                        count: 3,
                    },
                );
                vector
            }
            BuiltIn::VertexIndex
            | BuiltIn::InstanceIndex
            | BuiltIn::PrimitiveId
            | BuiltIn::InvocationId => {
                let uint = self.edit.type_int(32, false);
                register_type(
                    &mut self.types,
                    uint,
                    TypeNode::Int {
                        width: 32,
                        signed: false,
                    },
                );
                uint
            }
            _ => {
                return Err(Error::MessageUnsupported(format!(
                    "shader builtin {builtin:?} cannot record message coordinates"
                )));
            }
        };
        let pointer = self.edit.type_pointer(StorageClass::Input, pointee);
        register_type(
            &mut self.types,
            pointer,
            TypeNode::Pointer {
                storage: StorageClass::Input,
                pointee,
            },
        );
        let variable = self.edit.add_global_variable(pointer, StorageClass::Input);
        self.edit.add_decoration(
            variable,
            Decoration::BuiltIn,
            vec![Operand::BuiltIn(builtin)],
        );
        self.edit.append_entry_point_interface(self.entry, variable);
        self.types
            .variables
            .insert(variable, (pointer, StorageClass::Input));
        self.decorations
            .targets
            .entry(variable)
            .or_default()
            .push((Decoration::BuiltIn, vec![Operand::BuiltIn(builtin)]));
        let pair = (variable, pointee);
        self.builtins.insert(builtin, pair);
        Ok(pair)
    }

    fn load_builtin(
        &mut self,
        out: &mut Vec<Instruction>,
        builtin: BuiltIn,
    ) -> Result<(Word, Word)> {
        let (variable, pointee) = self.acquire_builtin(builtin)?;
        let value = self.append(out, Op::Load, pointee, vec![Operand::IdRef(variable)]);
        Ok((value, pointee))
    }

    fn scalar_word(
        &mut self,
        out: &mut Vec<Instruction>,
        value: Word,
        type_id: Word,
    ) -> Result<Word> {
        match self.types.node(type_id).cloned() {
            Some(TypeNode::Int {
                width: 32,
                signed: true,
            })
            | Some(TypeNode::Float { width: 32 }) => {
                Ok(self.append(out, Op::Bitcast, self.uint, vec![Operand::IdRef(value)]))
            }
            Some(TypeNode::Int {
                width: 32,
                signed: false,
            }) => Ok(value),
            Some(TypeNode::Bool) => Ok(self.append(
                out,
                Op::Select,
                self.uint,
                vec![
                    Operand::IdRef(value),
                    Operand::IdRef(self.one),
                    Operand::IdRef(self.zero),
                ],
            )),
            _ => Err(Error::MessageUnsupported(format!(
                "shader builtin value type %{type_id} cannot be encoded"
            ))),
        }
    }

    fn input_word(&mut self, out: &mut Vec<Instruction>, builtin: BuiltIn) -> Result<Word> {
        let (value, pointee) = self.load_builtin(out, builtin)?;
        self.scalar_word(out, value, pointee)
    }

    fn builtin_component(
        &mut self,
        out: &mut Vec<Instruction>,
        builtin: BuiltIn,
        component: u32,
    ) -> Result<Word> {
        let (value, pointee) = self.load_builtin(out, builtin)?;
        let (component_type, count) = match self.types.node(pointee) {
            Some(TypeNode::Vector { component, count }) => (*component, *count),
            _ => {
                return Err(Error::MessageUnsupported(format!(
                    "shader builtin {builtin:?} has no vector type"
                )));
            }
        };
        if component >= count {
            return Err(Error::MessageUnsupported(format!(
                "shader builtin {builtin:?} has no component {component}"
            )));
        }
        let extracted = self.append(
            out,
            Op::CompositeExtract,
            component_type,
            vec![Operand::IdRef(value), Operand::LiteralBit32(component)],
        );
        self.scalar_word(out, extracted, component_type)
    }

    fn invocation_words(&mut self, out: &mut Vec<Instruction>) -> Result<[Word; 4]> {
        let zero = self.zero;
        match self.stage {
            ShaderStage::Vertex => Ok([
                self.input_word(out, BuiltIn::VertexIndex)?,
                self.input_word(out, BuiltIn::InstanceIndex)?,
                zero,
                zero,
            ]),
            ShaderStage::TessellationControl => Ok([
                self.input_word(out, BuiltIn::PrimitiveId)?,
                self.input_word(out, BuiltIn::InvocationId)?,
                zero,
                zero,
            ]),
            ShaderStage::TessellationEvaluation => Ok([
                self.input_word(out, BuiltIn::PrimitiveId)?,
                self.builtin_component(out, BuiltIn::TessCoord, 0)?,
                self.builtin_component(out, BuiltIn::TessCoord, 1)?,
                self.builtin_component(out, BuiltIn::TessCoord, 2)?,
            ]),
            ShaderStage::Geometry => Ok([
                self.input_word(out, BuiltIn::PrimitiveId)?,
                self.input_word(out, BuiltIn::InvocationId)?,
                zero,
                zero,
            ]),
            ShaderStage::Fragment => Ok([
                self.builtin_component(out, BuiltIn::FragCoord, 0)?,
                self.builtin_component(out, BuiltIn::FragCoord, 1)?,
                zero,
                zero,
            ]),
            ShaderStage::Compute | ShaderStage::Task | ShaderStage::Mesh => Ok([
                self.builtin_component(out, BuiltIn::GlobalInvocationId, 0)?,
                self.builtin_component(out, BuiltIn::GlobalInvocationId, 1)?,
                self.builtin_component(out, BuiltIn::GlobalInvocationId, 2)?,
                zero,
            ]),
            ShaderStage::RayGeneration
            | ShaderStage::Intersection
            | ShaderStage::AnyHit
            | ShaderStage::ClosestHit
            | ShaderStage::Miss
            | ShaderStage::Callable => Ok([
                self.builtin_component(out, BuiltIn::LaunchIdKHR, 0)?,
                self.builtin_component(out, BuiltIn::LaunchIdKHR, 1)?,
                self.builtin_component(out, BuiltIn::LaunchIdKHR, 2)?,
                zero,
            ]),
            ShaderStage::Object | ShaderStage::Tile => Err(Error::MessageUnsupported(format!(
                "shader stage {} has no Vulkan invocation coordinates",
                self.stage.name()
            ))),
        }
    }

    fn split_u64(&mut self, out: &mut Vec<Instruction>, value: Word) -> [Word; 2] {
        let low = self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(value)]);
        let shift = self.edit.constant_u64(32);
        let high = self.append(
            out,
            Op::ShiftRightLogical,
            self.ulong,
            vec![Operand::IdRef(value), Operand::IdRef(shift)],
        );
        let high = self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(high)]);
        [low, high]
    }

    fn payload_words(
        &mut self,
        out: &mut Vec<Instruction>,
        encoding: ArgumentEncoding,
        value: Word,
    ) -> Result<Vec<Word>> {
        match encoding {
            ArgumentEncoding::Pointer => {
                let pointer = self.append(
                    out,
                    Op::ConvertPtrToU,
                    self.ulong,
                    vec![Operand::IdRef(value)],
                );
                Ok(self.split_u64(out, pointer).to_vec())
            }
            ArgumentEncoding::Scalar(info) => {
                let mut words = Vec::new();
                for component in 0..info.components {
                    let scalar = if info.components == 1 {
                        value
                    } else {
                        self.append(
                            out,
                            Op::CompositeExtract,
                            info.component_type,
                            vec![Operand::IdRef(value), Operand::LiteralBit32(component)],
                        )
                    };
                    match info.kind {
                        ScalarKind::Bool => words.push(self.append(
                            out,
                            Op::Select,
                            self.uint,
                            vec![
                                Operand::IdRef(scalar),
                                Operand::IdRef(self.one),
                                Operand::IdRef(self.zero),
                            ],
                        )),
                        ScalarKind::Uint32 => words.push(scalar),
                        ScalarKind::Int32 | ScalarKind::Float32 => {
                            let word = self.append(
                                out,
                                Op::Bitcast,
                                self.uint,
                                vec![Operand::IdRef(scalar)],
                            );
                            words.push(word);
                        }
                        ScalarKind::Uint64 => {
                            words.extend(self.split_u64(out, scalar));
                        }
                        ScalarKind::Int64 | ScalarKind::Float64 => {
                            let bits = self.append(
                                out,
                                Op::Bitcast,
                                self.ulong,
                                vec![Operand::IdRef(scalar)],
                            );
                            words.extend(self.split_u64(out, bits));
                        }
                    }
                }
                Ok(words)
            }
        }
    }

    fn store_word(&mut self, out: &mut Vec<Instruction>, address: Word, word: u32, value: Word) {
        let address = if word == 0 {
            address
        } else {
            let offset = self.edit.constant_u64(u64::from(word).saturating_mul(4));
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

    fn emit_call_prefix(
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
                Operand::SelectionControl(SelectionControl::NONE),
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

    fn emit_record_stores(&mut self, raw: &RawSite, count: Word) -> Result<Vec<Instruction>> {
        let mut out = Vec::new();
        let invocation = self.invocation_words(&mut out)?;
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
        let site_id = self.edit.constant_u32(raw.site.site);
        self.store_word(&mut out, address, SITE_WORD, site_id);
        for (index, word) in invocation.into_iter().enumerate() {
            self.store_word(&mut out, address, INVOCATION_WORD + index as u32, word);
        }
        let mut word = 0u32;
        for (arg, encoding) in raw.args.iter().zip(raw.encodings.iter()) {
            let words = self.payload_words(&mut out, *encoding, *arg)?;
            for value in words {
                if word >= MAX_PAYLOAD_WORDS {
                    return Err(Error::MessageUnsupported(format!(
                        "debug printf site {} payload exceeds {MAX_PAYLOAD_WORDS} words",
                        raw.site.site
                    )));
                }
                self.store_word(&mut out, address, ARGUMENT_WORD + word, value);
                word += 1;
            }
        }
        Ok(out)
    }

    fn rewrite_all(&mut self, raw_sites: &[RawSite]) -> Result<()> {
        let lookup: HashMap<(usize, usize, usize), usize> = raw_sites
            .iter()
            .enumerate()
            .map(|(index, raw)| ((raw.function, raw.block, raw.instruction), index))
            .collect();
        let functions = std::mem::take(&mut self.edit.module.functions);
        let mut rewritten = Vec::with_capacity(functions.len());
        let mut removed = HashSet::new();
        for (function_index, function) in functions.into_iter().enumerate() {
            rewritten.push(self.rewrite_function(
                function,
                function_index,
                &lookup,
                raw_sites,
                &mut removed,
            )?);
        }
        self.edit.module.functions = rewritten;
        if !removed.is_empty() {
            self.edit.module.debug_names.retain(|instruction| {
                !instruction
                    .operands
                    .iter()
                    .any(|operand| matches!(operand, Operand::IdRef(id) if removed.contains(id)))
            });
            self.edit.module.annotations.retain(|instruction| {
                !matches!(instruction.operands.first(), Some(Operand::IdRef(id)) if removed.contains(id))
            });
        }
        Ok(())
    }

    fn rewrite_function(
        &mut self,
        function: Function,
        function_index: usize,
        lookup: &HashMap<(usize, usize, usize), usize>,
        raw_sites: &[RawSite],
        removed: &mut HashSet<Word>,
    ) -> Result<Function> {
        let mut rewritten = Function {
            def: function.def,
            end: function.end,
            parameters: function.parameters,
            blocks: Vec::new(),
        };
        for (block_index, block) in function.blocks.into_iter().enumerate() {
            let mut pending_label = block.label;
            let mut pending = Vec::new();
            for (instruction_index, instruction) in block.instructions.into_iter().enumerate() {
                let Some(index) = lookup.get(&(function_index, block_index, instruction_index))
                else {
                    pending.push(instruction);
                    continue;
                };
                let raw = &raw_sites[*index];
                if let Some(result_id) = instruction.result_id {
                    removed.insert(result_id);
                }
                let merge_label = self.edit.fresh_id();
                let write_label = self.edit.fresh_id();
                let count = self.emit_call_prefix(&mut pending, write_label, merge_label);
                rewritten.blocks.push(Block {
                    label: pending_label.take(),
                    instructions: pending,
                });
                let mut writes = self.emit_record_stores(raw, count)?;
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
                pending = Vec::new();
                pending_label = Some(inst(Op::Label, None, Some(merge_label), vec![]));
            }
            rewritten.blocks.push(Block {
                label: pending_label,
                instructions: pending,
            });
        }
        Ok(rewritten)
    }
}

pub fn instrument(
    words: &[u32],
    stage: ShaderStage,
    site_base: u32,
    spec_id: Option<u32>,
    capacity: u32,
) -> Result<Option<Instrumented>> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::MessageCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let mut edit = EditModule::parse(words)?;
    let types = TypeIndex::collect(&edit.module);
    let decorations = DecorationIndex::collect(&edit.module);
    let raw_sites = collect_sites(&edit.module, &types, stage, site_base)?;
    if raw_sites.is_empty() {
        return Ok(None);
    }
    let entry = find_entry(&edit, stage)?;
    let spec_id = resolve_instrument_spec_id(&edit, spec_id)?;
    prepare_physical_module(&mut edit);
    let base = emit_address_spec_constant(&mut edit, spec_id);
    let mut emitter = Emitter::new(edit, types, decorations, entry, base, stage, capacity);
    emitter.rewrite_all(&raw_sites)?;
    let edit = emitter.into_edit();
    let sites = raw_sites.into_iter().map(|raw| raw.site).collect();
    Ok(Some(Instrumented {
        spirv: edit.assemble(),
        sites,
        spec_id,
    }))
}

pub fn decode_records(
    sites: &[MessageSite],
    bytes: &[u8],
    capacity: u32,
) -> Result<(Vec<Message>, bool)> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::MessageCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let needed = HEADER_BYTES as usize + capacity as usize * RECORD_BYTES as usize;
    if bytes.len() < needed {
        return Err(Error::MessageBuffer {
            bytes: bytes.len(),
            capacity,
            needed,
        });
    }
    let total = read_u32(bytes, 0);
    let written = total.min(capacity);
    let mut messages = Vec::with_capacity(written as usize);
    for slot in 0..written {
        let base = HEADER_BYTES as usize + slot as usize * RECORD_BYTES as usize;
        let site_id = read_u32(bytes, base);
        let site = sites
            .iter()
            .find(|site| site.site == site_id)
            .ok_or(Error::MessageSite {
                slot,
                site: site_id,
                sites: sites.len() as u32,
            })?;
        let invocation = decode_invocation(
            site.stage,
            [
                read_u32(bytes, base + 4),
                read_u32(bytes, base + 8),
                read_u32(bytes, base + 12),
                read_u32(bytes, base + 16),
            ],
        )?;
        let mut offset = base + PREFIX_WORDS as usize * 4;
        let mut arguments = Vec::with_capacity(site.arguments.len());
        for argument in &site.arguments {
            let mut values = Vec::with_capacity(argument.components as usize);
            for _ in 0..argument.components {
                let (value, consumed) = decode_value(argument.kind, bytes, offset)?;
                values.push(value);
                offset += consumed * 4;
            }
            arguments.push(MessageArgumentValue {
                kind: argument.kind,
                values,
            });
        }
        let text = format_message(&site.format, &arguments)?;
        messages.push(Message {
            site: site_id,
            stage: site.stage,
            invocation,
            text,
        });
    }
    Ok((messages, total > capacity))
}

fn decode_invocation(stage: ShaderStage, words: [u32; 4]) -> Result<MessageInvocation> {
    Ok(match stage {
        ShaderStage::Vertex => MessageInvocation::Vertex {
            vertex: words[0],
            instance: words[1],
        },
        ShaderStage::TessellationControl => MessageInvocation::TessellationControl {
            patch: words[0],
            vertex: words[1],
        },
        ShaderStage::TessellationEvaluation => MessageInvocation::TessellationEvaluation {
            patch: words[0],
            coord: [
                f32::from_bits(words[1]),
                f32::from_bits(words[2]),
                f32::from_bits(words[3]),
            ],
        },
        ShaderStage::Geometry => MessageInvocation::Geometry {
            primitive: words[0],
            invocation: words[1],
        },
        ShaderStage::Fragment => MessageInvocation::Fragment {
            x: f32::from_bits(words[0]),
            y: f32::from_bits(words[1]),
        },
        ShaderStage::Compute | ShaderStage::Task | ShaderStage::Mesh => MessageInvocation::Global {
            x: words[0],
            y: words[1],
            z: words[2],
        },
        ShaderStage::RayGeneration
        | ShaderStage::Intersection
        | ShaderStage::AnyHit
        | ShaderStage::ClosestHit
        | ShaderStage::Miss
        | ShaderStage::Callable => MessageInvocation::Ray {
            x: words[0],
            y: words[1],
            z: words[2],
        },
        ShaderStage::Object | ShaderStage::Tile => {
            return Err(Error::MessageUnsupported(format!(
                "shader stage {} has no message invocation coordinates",
                stage.name()
            )));
        }
    })
}

fn decode_value(kind: ScalarKind, bytes: &[u8], offset: usize) -> Result<(ScalarValue, usize)> {
    Ok(match kind {
        ScalarKind::Bool => (ScalarValue::Bool(read_u32(bytes, offset) != 0), 1),
        ScalarKind::Int32 => (ScalarValue::Int32(read_u32(bytes, offset) as i32), 1),
        ScalarKind::Uint32 => (ScalarValue::Uint32(read_u32(bytes, offset)), 1),
        ScalarKind::Float32 => (
            ScalarValue::Float32(f32::from_bits(read_u32(bytes, offset))),
            1,
        ),
        ScalarKind::Int64 => {
            let bits = read_u64(bytes, offset);
            (ScalarValue::Int64(bits as i64), 2)
        }
        ScalarKind::Uint64 => (ScalarValue::Uint64(read_u64(bytes, offset)), 2),
        ScalarKind::Float64 => (
            ScalarValue::Float64(f64::from_bits(read_u64(bytes, offset))),
            2,
        ),
    })
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("message buffer holds whole words"),
    )
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from(read_u32(bytes, offset)) | (u64::from(read_u32(bytes, offset + 4)) << 32)
}

#[derive(Clone, Copy, Debug)]
enum FormatKind {
    Signed,
    Unsigned,
    Octal,
    HexLower,
    HexUpper,
    LongSigned,
    LongUnsigned,
    LongHexLower,
    LongHexUpper,
    FixedLower,
    FixedUpper,
    ExpLower,
    ExpUpper,
    GeneralLower,
    GeneralUpper,
    HexFloatLower,
    HexFloatUpper,
    Pointer,
}

#[derive(Clone, Copy)]
struct Directive {
    zero: bool,
    width: Option<usize>,
    precision: Option<usize>,
    vector: Option<usize>,
    kind: FormatKind,
}

const MAX_FIELD: usize = 4096;

fn parse_digits(chars: &[char], index: &mut usize) -> Option<usize> {
    let start = *index;
    let mut value = 0usize;
    while let Some(digit) = chars
        .get(*index)
        .and_then(|character| character.to_digit(10))
    {
        value = value.checked_mul(10)?.checked_add(digit as usize)?;
        if value > MAX_FIELD {
            return None;
        }
        *index += 1;
    }
    if *index == start { None } else { Some(value) }
}

fn parse_kind(chars: &[char], index: &mut usize) -> Result<FormatKind> {
    let Some(&current) = chars.get(*index) else {
        return Err(Error::MessageFormat(
            "format string ends inside a specifier".to_owned(),
        ));
    };
    if current == 'u' && chars.get(*index + 1) == Some(&'l') {
        *index += 2;
        return Ok(FormatKind::LongHexLower);
    }
    if current == 'l' {
        *index += 1;
        let Some(&next) = chars.get(*index) else {
            return Err(Error::MessageFormat(
                "format string ends inside a length modifier".to_owned(),
            ));
        };
        *index += 1;
        return match next {
            'u' => Ok(FormatKind::LongUnsigned),
            'd' => Ok(FormatKind::LongSigned),
            'x' => Ok(FormatKind::LongHexLower),
            'X' => Ok(FormatKind::LongHexUpper),
            _ => Err(Error::MessageFormat(format!(
                "unsupported length specifier l{next}"
            ))),
        };
    }
    *index += 1;
    match current {
        'd' | 'i' => Ok(FormatKind::Signed),
        'u' => Ok(FormatKind::Unsigned),
        'o' => Ok(FormatKind::Octal),
        'x' => Ok(FormatKind::HexLower),
        'X' => Ok(FormatKind::HexUpper),
        'f' => Ok(FormatKind::FixedLower),
        'F' => Ok(FormatKind::FixedUpper),
        'e' => Ok(FormatKind::ExpLower),
        'E' => Ok(FormatKind::ExpUpper),
        'g' => Ok(FormatKind::GeneralLower),
        'G' => Ok(FormatKind::GeneralUpper),
        'a' => Ok(FormatKind::HexFloatLower),
        'A' => Ok(FormatKind::HexFloatUpper),
        'p' => Ok(FormatKind::Pointer),
        _ => Err(Error::MessageFormat(format!(
            "unsupported specifier %{current}"
        ))),
    }
}

fn parse_directive(chars: &[char], index: &mut usize) -> Result<Directive> {
    let zero = chars.get(*index) == Some(&'0');
    if zero {
        *index += 1;
    }
    let width = parse_digits(chars, index);
    let precision = if chars.get(*index) == Some(&'.') {
        *index += 1;
        match parse_digits(chars, index) {
            Some(value) => Some(value),
            None => {
                if chars
                    .get(*index)
                    .and_then(|character| character.to_digit(10))
                    .is_none()
                    && chars
                        .get(*index)
                        .is_some_and(|character| character.is_ascii_digit())
                {
                    return Err(Error::MessageFormat(
                        "format precision is above the supported limit".to_owned(),
                    ));
                }
                Some(0)
            }
        }
    } else {
        None
    };
    let vector = if chars.get(*index) == Some(&'v') {
        *index += 1;
        let Some(component) = chars.get(*index) else {
            return Err(Error::MessageFormat(
                "format string ends inside a vector specifier".to_owned(),
            ));
        };
        let count = match component {
            '2' => 2,
            '3' => 3,
            '4' => 4,
            _ => {
                return Err(Error::MessageFormat(format!(
                    "unsupported vector width {component}"
                )));
            }
        };
        *index += 1;
        Some(count)
    } else {
        None
    };
    let kind = parse_kind(chars, index)?;
    if matches!(kind, FormatKind::Pointer) && vector.is_some() {
        return Err(Error::MessageFormat(
            "vector pointer specifiers are not supported".to_owned(),
        ));
    }
    Ok(Directive {
        zero,
        width,
        precision,
        vector,
        kind,
    })
}

pub fn format_message(format: &str, arguments: &[MessageArgumentValue]) -> Result<String> {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    let mut next_argument = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character != '%' {
            out.push(character);
            index += 1;
            continue;
        }
        index += 1;
        if chars.get(index) == Some(&'%') {
            out.push('%');
            index += 1;
            continue;
        }
        let directive = parse_directive(&chars, &mut index)?;
        let argument = arguments.get(next_argument).ok_or_else(|| {
            Error::MessageFormat("format string needs more arguments than were captured".to_owned())
        })?;
        next_argument += 1;
        let expected = directive.vector.unwrap_or(1);
        if argument.values.len() != expected {
            return Err(Error::MessageFormat(format!(
                "format expects a value of {expected} component(s), but the argument has {}",
                argument.values.len()
            )));
        }
        let mut rendered = Vec::with_capacity(expected);
        for value in &argument.values {
            rendered.push(format_scalar(&directive, *value)?);
        }
        out.push_str(&rendered.join(", "));
    }
    Ok(out)
}

fn format_scalar(directive: &Directive, value: ScalarValue) -> Result<String> {
    let width = directive.width;
    let zero = directive.zero;
    let text = match directive.kind {
        FormatKind::Signed | FormatKind::LongSigned => {
            let number = signed_value(value).ok_or_else(|| type_mismatch(directive, value))?;
            let negative = number < 0;
            let magnitude = number.unsigned_abs();
            let mut digits = magnitude.to_string();
            apply_integer_precision(&mut digits, directive.precision);
            let sign = if negative { "-" } else { "" };
            pad_number(sign, &digits, width, zero && directive.precision.is_none())
        }
        FormatKind::Unsigned
        | FormatKind::LongUnsigned
        | FormatKind::Octal
        | FormatKind::HexLower
        | FormatKind::HexUpper
        | FormatKind::LongHexLower
        | FormatKind::LongHexUpper => {
            let number = unsigned_value(value).ok_or_else(|| type_mismatch(directive, value))?;
            let mut digits = match directive.kind {
                FormatKind::Octal => format!("{number:o}"),
                FormatKind::HexLower | FormatKind::LongHexLower => format!("{number:x}"),
                FormatKind::HexUpper | FormatKind::LongHexUpper => format!("{number:X}"),
                _ => number.to_string(),
            };
            apply_integer_precision(&mut digits, directive.precision);
            pad_number("", &digits, width, zero && directive.precision.is_none())
        }
        FormatKind::Pointer => {
            let number = unsigned_value(value).ok_or_else(|| type_mismatch(directive, value))?;
            let digits = format!("{number:x}");
            pad_number("0x", &digits, width, zero)
        }
        FormatKind::FixedLower | FormatKind::FixedUpper => {
            let number = float_value(value).ok_or_else(|| type_mismatch(directive, value))?;
            let precision = directive.precision.unwrap_or(6);
            let mut text = format!("{number:.precision$}");
            if matches!(directive.kind, FormatKind::FixedUpper) {
                text = text.to_uppercase();
            }
            pad_float(text, width, zero)
        }
        FormatKind::ExpLower | FormatKind::ExpUpper => {
            let number = float_value(value).ok_or_else(|| type_mismatch(directive, value))?;
            let precision = directive.precision.unwrap_or(6);
            let uppercase = matches!(directive.kind, FormatKind::ExpUpper);
            let text = format_exponential(number, precision, uppercase);
            pad_float(text, width, zero)
        }
        FormatKind::GeneralLower | FormatKind::GeneralUpper => {
            let number = float_value(value).ok_or_else(|| type_mismatch(directive, value))?;
            let precision = directive.precision.unwrap_or(6);
            let uppercase = matches!(directive.kind, FormatKind::GeneralUpper);
            let text = format_general(number, precision, uppercase);
            pad_float(text, width, zero)
        }
        FormatKind::HexFloatLower | FormatKind::HexFloatUpper => {
            let number = float_value(value).ok_or_else(|| type_mismatch(directive, value))?;
            let uppercase = matches!(directive.kind, FormatKind::HexFloatUpper);
            let text = format_hex_float(number, directive.precision, uppercase);
            pad_float(text, width, zero)
        }
    };
    Ok(text)
}

fn type_mismatch(directive: &Directive, value: ScalarValue) -> Error {
    Error::MessageFormat(format!(
        "format specifier requires a different argument type than {value:?} (kind {:?})",
        directive.kind
    ))
}

fn signed_value(value: ScalarValue) -> Option<i64> {
    Some(match value {
        ScalarValue::Bool(value) => i64::from(value),
        ScalarValue::Int32(value) => i64::from(value),
        ScalarValue::Uint32(value) => i64::from(value as i32),
        ScalarValue::Int64(value) => value,
        ScalarValue::Uint64(value) => value as i64,
        ScalarValue::Float32(_) | ScalarValue::Float64(_) => return None,
    })
}

fn unsigned_value(value: ScalarValue) -> Option<u64> {
    Some(match value {
        ScalarValue::Bool(value) => u64::from(value),
        ScalarValue::Int32(value) => u64::from(value as u32),
        ScalarValue::Uint32(value) => u64::from(value),
        ScalarValue::Int64(value) => value as u64,
        ScalarValue::Uint64(value) => value,
        ScalarValue::Float32(_) | ScalarValue::Float64(_) => return None,
    })
}

fn float_value(value: ScalarValue) -> Option<f64> {
    match value {
        ScalarValue::Float32(value) => Some(f64::from(value)),
        ScalarValue::Float64(value) => Some(value),
        _ => None,
    }
}

fn apply_integer_precision(digits: &mut String, precision: Option<usize>) {
    if let Some(precision) = precision
        && digits.len() < precision
    {
        let padding = precision - digits.len();
        *digits = format!("{}{digits}", "0".repeat(padding));
    }
}

fn pad_number(sign: &str, digits: &str, width: Option<usize>, zero: bool) -> String {
    let width = width.unwrap_or(0);
    let length = sign.len() + digits.len();
    if length >= width {
        return format!("{sign}{digits}");
    }
    let padding = width - length;
    if zero {
        format!("{sign}{}{digits}", "0".repeat(padding))
    } else {
        format!("{}{sign}{digits}", " ".repeat(padding))
    }
}

fn pad_float(text: String, width: Option<usize>, zero: bool) -> String {
    let width = width.unwrap_or(0);
    let length = text.len();
    if length >= width {
        return text;
    }
    let padding = width - length;
    if zero && (text.starts_with('-') || text.starts_with('+')) {
        let sign = &text[..1];
        format!("{sign}{}{}", "0".repeat(padding), &text[1..])
    } else if zero {
        format!("{}{text}", "0".repeat(padding))
    } else {
        format!("{}{text}", " ".repeat(padding))
    }
}

fn format_exponential(value: f64, precision: usize, uppercase: bool) -> String {
    if !value.is_finite() {
        return if uppercase {
            value.to_string().to_uppercase()
        } else {
            value.to_string()
        };
    }
    let raw = format!("{value:.precision$e}");
    let Some((mantissa, exponent)) = raw.split_once('e') else {
        return if uppercase { raw.to_uppercase() } else { raw };
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return raw;
    };
    let marker = if uppercase { 'E' } else { 'e' };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}{marker}{sign}{:02}", exponent.unsigned_abs())
}

fn trim_decimal(text: String) -> String {
    if !text.contains('.') {
        return text;
    }
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_owned()
}

fn format_general(value: f64, precision: usize, uppercase: bool) -> String {
    if !value.is_finite() {
        return if uppercase {
            value.to_string().to_uppercase()
        } else {
            value.to_string()
        };
    }
    let precision = precision.max(1);
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let exponent = value.abs().log10().floor() as i32;
    if exponent < -4 || exponent >= precision as i32 {
        let raw = format_exponential(value, precision - 1, uppercase);
        let (mantissa, exponent) = raw
            .split_once(if uppercase { 'E' } else { 'e' })
            .expect("exponential format has an exponent marker");
        let mantissa = trim_decimal(mantissa.to_owned());
        format!("{mantissa}{}{exponent}", if uppercase { 'E' } else { 'e' })
    } else {
        let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
        let raw = format!("{value:.decimals$}");
        trim_decimal(raw)
    }
}

fn format_hex_float(value: f64, precision: Option<usize>, uppercase: bool) -> String {
    if !value.is_finite() {
        return if uppercase {
            value.to_string().to_uppercase()
        } else {
            value.to_string()
        };
    }
    let bits = value.to_bits();
    let negative = (bits >> 63) != 0;
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    let (sign, mut exponent, fraction) = if exponent_bits == 0 {
        if fraction == 0 {
            (if negative { "-" } else { "" }, 0, 0)
        } else {
            let mut exponent = -1022;
            let mut fraction = fraction;
            while (fraction & (1u64 << 52)) == 0 {
                fraction <<= 1;
                exponent -= 1;
            }
            fraction &= (1u64 << 52) - 1;
            (if negative { "-" } else { "" }, exponent, fraction)
        }
    } else {
        (
            if negative { "-" } else { "" },
            exponent_bits - 1023,
            fraction,
        )
    };
    let mut digits = format!("{fraction:013x}");
    if let Some(precision) = precision {
        if precision < digits.len() {
            digits.truncate(precision);
        } else {
            digits.push_str(&"0".repeat(precision - digits.len()));
        }
    } else {
        digits = digits.trim_end_matches('0').to_owned();
    }
    if uppercase {
        digits = digits.to_uppercase();
    }
    let prefix = if uppercase { "0X" } else { "0x" };
    let fraction = if digits.is_empty() {
        String::new()
    } else {
        format!(".{digits}")
    };
    let marker = if uppercase { 'P' } else { 'p' };
    let sign_exponent = if exponent < 0 {
        exponent = -exponent;
        '-'
    } else {
        '+'
    };
    format!("{sign}{prefix}1{fraction}{marker}{sign_exponent}{exponent}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument(kind: ScalarKind, values: &[ScalarValue]) -> MessageArgumentValue {
        MessageArgumentValue {
            kind,
            values: values.to_vec(),
        }
    }

    #[test]
    fn formats_integer_float_vector_and_pointer_directives() {
        let values = vec![
            argument(ScalarKind::Int32, &[ScalarValue::Int32(-12)]),
            argument(ScalarKind::Uint32, &[ScalarValue::Uint32(0x2a)]),
            argument(ScalarKind::Float32, &[ScalarValue::Float32(3.5)]),
            argument(
                ScalarKind::Float32,
                &[
                    ScalarValue::Float32(1.2),
                    ScalarValue::Float32(2.2),
                    ScalarValue::Float32(3.2),
                    ScalarValue::Float32(4.2),
                ],
            ),
            argument(
                ScalarKind::Uint64,
                &[ScalarValue::Uint64(0x2000_0000_0000_0001)],
            ),
            argument(
                ScalarKind::Uint64,
                &[ScalarValue::Uint64(0x2000_0000_0000_0001)],
            ),
            argument(ScalarKind::Uint64, &[ScalarValue::Uint64(0x1234)]),
        ];
        let text = format_message(
            "int=%d hex=%08x f=%1.2f v=%1.2v4f lu=%lu lx=0x%lx p=%p %%",
            &values,
        )
        .unwrap();
        assert_eq!(
            text,
            "int=-12 hex=0000002a f=3.50 v=1.20, 2.20, 3.20, 4.20 lu=2305843009213693953 lx=0x2000000000000001 p=0x1234 %"
        );
    }

    #[test]
    fn formats_exponents_general_and_hex_floats() {
        let values = vec![
            argument(ScalarKind::Float64, &[ScalarValue::Float64(1234.5)]),
            argument(ScalarKind::Float64, &[ScalarValue::Float64(1234.5)]),
            argument(ScalarKind::Float64, &[ScalarValue::Float64(0.00012345)]),
            argument(ScalarKind::Float64, &[ScalarValue::Float64(1.5)]),
        ];
        let text = format_message("exp=%1.2e general=%g small=%g hex=%a", &values).unwrap();
        assert_eq!(
            text,
            "exp=1.23e+03 general=1234.5 small=0.00012345 hex=0x1.8p+0"
        );
    }

    #[test]
    fn rejects_malformed_format_and_argument_mismatches() {
        assert!(matches!(
            format_message("%", &[]),
            Err(Error::MessageFormat(_))
        ));
        assert!(matches!(
            format_message("%s", &[]),
            Err(Error::MessageFormat(_))
        ));
        assert!(matches!(
            format_message("%d", &[]),
            Err(Error::MessageFormat(_))
        ));
        assert!(matches!(
            format_message(
                "%d",
                &[argument(ScalarKind::Float32, &[ScalarValue::Float32(1.0)])]
            ),
            Err(Error::MessageFormat(_))
        ));
        assert!(matches!(
            format_message(
                "%v2f",
                &[argument(ScalarKind::Float32, &[ScalarValue::Float32(1.0)])]
            ),
            Err(Error::MessageFormat(_))
        ));
        assert!(matches!(
            format_message(
                "%99999d",
                &[argument(ScalarKind::Int32, &[ScalarValue::Int32(1)])]
            ),
            Err(Error::MessageFormat(_))
        ));
    }
}
