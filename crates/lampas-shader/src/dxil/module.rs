use std::collections::{BTreeMap, BTreeSet};

use crate::dxil::bitcode::{
    self, Block, CST_AGGREGATE, CST_CE_CAST, CST_FLOAT, CST_INTEGER, CST_NULL, CST_UNDEF,
    CST_WIDE_INTEGER, Entry, METADATA_KIND, METADATA_NAME, METADATA_NAMED_NODE, METADATA_NODE,
    METADATA_STRING, METADATA_VALUE, MODULE_BLOCK, TYPE_ARRAY, TYPE_BFLOAT, TYPE_BLOCK,
    TYPE_DOUBLE, TYPE_FLOAT, TYPE_FUNCTION, TYPE_FUNCTION_OLD, TYPE_HALF, TYPE_INTEGER,
    TYPE_METADATA, TYPE_POINTER, TYPE_STRUCT_ANON, TYPE_STRUCT_NAME, TYPE_STRUCT_NAMED,
    TYPE_VECTOR, TYPE_VOID,
};
use crate::error::{Error, Result};

const MAX_TYPES: usize = 1 << 16;
const MAX_CONSTANTS: usize = 1 << 20;
const MAX_METADATA: usize = 1 << 20;
const MAX_TYPE_DEPTH: u32 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IrType {
    Void,
    Half,
    BFloat,
    Float,
    Double,
    Integer(u32),
    Pointer(u32),
    Vector {
        count: u64,
        element: u32,
    },
    Array {
        count: u64,
        element: u32,
    },
    Struct {
        name: String,
        packed: bool,
        elements: Vec<u32>,
    },
    Function {
        vararg: bool,
        result: u32,
        params: Vec<u32>,
    },
    Metadata,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Constant {
    Undef {
        ty: u32,
    },
    Null {
        ty: u32,
    },
    Integer {
        ty: u32,
        value: i64,
        raw: u64,
    },
    Float {
        ty: u32,
        bits: u64,
    },
    Aggregate {
        ty: u32,
        elements: Vec<u32>,
    },
    Cast {
        ty: u32,
        opcode: u64,
        source_type: u32,
        source: u32,
    },
    Other {
        ty: u32,
    },
}

impl Constant {
    pub fn ty(&self) -> u32 {
        match self {
            Self::Undef { ty }
            | Self::Null { ty }
            | Self::Integer { ty, .. }
            | Self::Float { ty, .. }
            | Self::Aggregate { ty, .. }
            | Self::Cast { ty, .. }
            | Self::Other { ty } => *ty,
        }
    }

    pub fn integer(&self) -> Option<i64> {
        match self {
            Self::Integer { value, .. } => Some(*value),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MdOperand {
    Null,
    Node(u32),
    Value { ty: u32, value: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum MdItem {
    String(String),
    Value { ty: u32, value: u32 },
    Node(Vec<u64>),
    DistinctNode(Vec<u64>),
    Forward(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ValueSlot {
    Global,
    Constant(u32),
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub value_names: BTreeMap<u32, String>,
    pub integer_literals: BTreeSet<i64>,
    pub types: Vec<IrType>,
    pub constants: Vec<Constant>,
    pub values: Vec<ValueSlot>,
    pub metadata: Vec<MdItem>,
    pub named_metadata: Vec<(String, Vec<u32>)>,
}

fn string(fields: &[u64]) -> String {
    fields
        .iter()
        .filter_map(|value| u8::try_from(*value).ok())
        .map(|byte| byte as char)
        .collect()
}

fn parse_types(block: &Block, types: &mut Vec<IrType>) -> Result<()> {
    let mut pending_name = String::new();
    for record in block.records() {
        if types.len() >= MAX_TYPES {
            return Err(Error::BitcodeMalformed("type table is implausibly large"));
        }
        let ty = match record.code {
            bitcode::TYPE_NUMENTRY => continue,
            TYPE_VOID => Some(IrType::Void),
            TYPE_HALF => Some(IrType::Half),
            TYPE_BFLOAT => Some(IrType::BFloat),
            TYPE_FLOAT => Some(IrType::Float),
            TYPE_DOUBLE => Some(IrType::Double),
            TYPE_METADATA => Some(IrType::Metadata),
            TYPE_INTEGER => record
                .fields
                .first()
                .map(|width| IrType::Integer(*width as u32)),
            TYPE_POINTER => record
                .fields
                .first()
                .map(|pointee| IrType::Pointer(*pointee as u32)),
            TYPE_VECTOR => match (record.fields.first(), record.fields.get(1)) {
                (Some(count), Some(element)) => Some(IrType::Vector {
                    count: *count,
                    element: *element as u32,
                }),
                _ => None,
            },
            TYPE_ARRAY => match (record.fields.first(), record.fields.get(1)) {
                (Some(count), Some(element)) => Some(IrType::Array {
                    count: *count,
                    element: *element as u32,
                }),
                _ => None,
            },
            TYPE_STRUCT_ANON => Some(IrType::Struct {
                name: String::new(),
                packed: record.fields.first().copied().unwrap_or(0) != 0,
                elements: record.fields[1..]
                    .iter()
                    .map(|field| *field as u32)
                    .collect(),
            }),
            TYPE_STRUCT_NAME => {
                pending_name = string(&record.fields);
                continue;
            }
            TYPE_STRUCT_NAMED => {
                let name = std::mem::take(&mut pending_name);
                Some(IrType::Struct {
                    name,
                    packed: record.fields.first().copied().unwrap_or(0) != 0,
                    elements: record.fields[1..]
                        .iter()
                        .map(|field| *field as u32)
                        .collect(),
                })
            }
            TYPE_FUNCTION => Some(IrType::Function {
                vararg: record.fields.first().copied().unwrap_or(0) != 0,
                result: record.fields.get(1).copied().unwrap_or(0) as u32,
                params: record.fields[2..]
                    .iter()
                    .map(|field| *field as u32)
                    .collect(),
            }),
            TYPE_FUNCTION_OLD => Some(IrType::Function {
                vararg: record.fields.first().copied().unwrap_or(0) != 0,
                result: record.fields.get(2).copied().unwrap_or(0) as u32,
                params: record.fields[3..]
                    .iter()
                    .map(|field| *field as u32)
                    .collect(),
            }),
            _ => Some(IrType::Other),
        };
        if let Some(ty) = ty {
            types.push(ty);
        }
    }
    Ok(())
}

fn parse_constants(
    block: &Block,
    constants: &mut Vec<Constant>,
    values: &mut Vec<ValueSlot>,
    types: &[IrType],
) -> Result<()> {
    let mut current_type = types
        .iter()
        .position(|ty| matches!(ty, IrType::Integer(_)))
        .map(|index| index as u32)
        .unwrap_or(0);
    for record in block.records() {
        if record.code == bitcode::CST_SETTYPE {
            current_type = record.fields.first().copied().unwrap_or(0) as u32;
            continue;
        }
        if constants.len() >= MAX_CONSTANTS {
            return Err(Error::BitcodeMalformed(
                "constant table is implausibly large",
            ));
        }
        let ty = current_type;
        let constant = match record.code {
            CST_UNDEF => Constant::Undef { ty },
            CST_NULL => {
                if matches!(types.get(ty as usize), Some(IrType::Integer(_))) {
                    Constant::Integer {
                        ty,
                        value: 0,
                        raw: 0,
                    }
                } else {
                    Constant::Null { ty }
                }
            }
            CST_INTEGER => {
                let raw = record.fields.first().copied().unwrap_or(0);
                Constant::Integer {
                    ty,
                    value: bitcode::signed_decode(raw),
                    raw,
                }
            }
            CST_WIDE_INTEGER => {
                let mut value: i64 = 0;
                for (index, word) in record.fields.iter().enumerate() {
                    let limb = bitcode::signed_decode(*word) as u64;
                    if index == 0 {
                        value = limb as i64;
                    } else if index == 1 {
                        value = (value & 0xffff_ffff) | ((limb as i64) << 32);
                    }
                }
                Constant::Integer {
                    ty,
                    value,
                    raw: value as u64,
                }
            }
            CST_FLOAT => Constant::Float {
                ty,
                bits: record.fields.first().copied().unwrap_or(0),
            },
            CST_AGGREGATE => Constant::Aggregate {
                ty,
                elements: record.fields.iter().map(|field| *field as u32).collect(),
            },
            CST_CE_CAST => Constant::Cast {
                ty,
                opcode: record.fields.first().copied().unwrap_or(0),
                source_type: record.fields.first().copied().unwrap_or(0) as u32,
                source: record.fields.get(1).copied().unwrap_or(0) as u32,
            },
            _ => Constant::Other { ty },
        };
        values.push(ValueSlot::Constant(constants.len() as u32));
        constants.push(constant);
    }
    Ok(())
}

fn collect_function_literals(block: &Block, literals: &mut BTreeSet<i64>) {
    for entry in &block.entries {
        let Entry::Block(child) = entry else {
            continue;
        };
        if child.id == bitcode::CONSTANTS_BLOCK {
            for record in child.records() {
                if record.code == bitcode::CST_INTEGER
                    && let Some(value) = record.fields.first()
                {
                    literals.insert(bitcode::signed_decode(*value));
                }
            }
        } else if child.id == bitcode::FUNCTION_BLOCK {
            collect_function_literals(child, literals);
        }
    }
}

fn parse_value_symtab(block: &Block, module: &mut Module) {
    for record in block.records() {
        if record.code != 1 || record.fields.len() < 2 {
            continue;
        }
        let id = record.fields[0] as u32;
        let name = record.fields[1..]
            .iter()
            .filter_map(|value| u8::try_from(*value).ok())
            .map(|byte| byte as char)
            .collect();
        module.value_names.insert(id, name);
    }
}

fn parse_metadata(block: &Block, module: &mut Module) -> Result<()> {
    let mut names: Vec<String> = Vec::new();
    let mut named_refs: Vec<Vec<u64>> = Vec::new();
    for record in block.records() {
        match record.code {
            METADATA_NAME => {
                names.push(string(&record.fields));
                continue;
            }
            METADATA_NAMED_NODE => {
                let refs = record
                    .fields
                    .iter()
                    .map(|reference| reference + 1)
                    .collect();
                named_refs.push(refs);
                continue;
            }
            METADATA_KIND => {
                continue;
            }
            _ => {}
        }
        if module.metadata.len() >= MAX_METADATA {
            return Err(Error::BitcodeMalformed(
                "metadata table is implausibly large",
            ));
        }
        let item = match record.code {
            METADATA_STRING => MdItem::String(string(&record.fields)),
            METADATA_VALUE => MdItem::Value {
                ty: record.fields.first().copied().unwrap_or(0) as u32,
                value: record.fields.get(1).copied().unwrap_or(0) as u32,
            },
            METADATA_NODE => MdItem::Node(record.fields.to_vec()),
            bitcode::METADATA_DISTINCT_NODE => MdItem::DistinctNode(record.fields.to_vec()),
            other => MdItem::Forward(other),
        };
        module.metadata.push(item);
    }
    for (index, refs) in named_refs.into_iter().enumerate() {
        let Some(name) = names.get(index) else {
            continue;
        };
        module.named_metadata.push((
            name.clone(),
            refs.iter().map(|value| *value as u32).collect(),
        ));
    }
    Ok(())
}

pub fn parse(data: &[u8]) -> Result<Module> {
    let tree = bitcode::parse(data)?;
    let mut module = Module::default();
    for module_block in tree.blocks().filter(|block| block.id == MODULE_BLOCK) {
        for entry in &module_block.entries {
            let Entry::Block(block) = entry else {
                continue;
            };
            if block.id == TYPE_BLOCK {
                parse_types(block, &mut module.types)?;
            }
        }
        for entry in &module_block.entries {
            match entry {
                Entry::Record(record)
                    if matches!(
                        record.code,
                        bitcode::MODULE_FUNCTION
                            | bitcode::MODULE_GLOBALVAR
                            | bitcode::MODULE_ALIAS
                    ) =>
                {
                    module.values.push(ValueSlot::Global);
                }
                Entry::Record(_) => {}
                Entry::Block(block) => match block.id {
                    bitcode::CONSTANTS_BLOCK => {
                        parse_constants(
                            block,
                            &mut module.constants,
                            &mut module.values,
                            &module.types,
                        )?;
                    }
                    bitcode::METADATA_BLOCK => {
                        parse_metadata(block, &mut module)?;
                    }
                    bitcode::VALUE_SYMTAB_BLOCK => {
                        parse_value_symtab(block, &mut module);
                    }
                    bitcode::FUNCTION_BLOCK => {
                        collect_function_literals(block, &mut module.integer_literals);
                    }
                    _ => {}
                },
            }
        }
    }
    if tree.first_block(MODULE_BLOCK).is_none() {
        return Err(Error::BitcodeMalformed("missing module block"));
    }
    for constant in &module.constants {
        if let Some(value) = constant.integer() {
            module.integer_literals.insert(value);
        }
    }
    Ok(module)
}

impl Module {
    pub fn ty(&self, id: u32) -> Option<&IrType> {
        self.types.get(id as usize)
    }

    pub fn constant(&self, id: u32) -> Option<&Constant> {
        match self.values.get(id as usize) {
            Some(ValueSlot::Constant(index)) => self.constants.get(*index as usize),
            _ => None,
        }
    }

    pub fn md_operand(&self, index: u64) -> MdOperand {
        if index == 0 {
            return MdOperand::Null;
        }
        let slot = index - 1;
        match self.metadata.get(slot as usize) {
            Some(MdItem::String(_)) | Some(MdItem::Node(_)) | Some(MdItem::DistinctNode(_)) => {
                MdOperand::Node(slot as u32)
            }
            Some(MdItem::Value { ty, value }) => MdOperand::Value {
                ty: *ty,
                value: *value,
            },
            _ => MdOperand::Null,
        }
    }

    pub fn md_node(&self, index: u64) -> Option<Vec<u64>> {
        if index == 0 {
            return None;
        }
        match self.metadata.get((index - 1) as usize) {
            Some(MdItem::Node(fields)) | Some(MdItem::DistinctNode(fields)) => Some(fields.clone()),
            _ => None,
        }
    }

    pub fn md_string(&self, index: u64) -> Option<String> {
        if index == 0 {
            return None;
        }
        match self.metadata.get((index - 1) as usize) {
            Some(MdItem::String(value)) => Some(value.clone()),
            _ => None,
        }
    }

    pub fn md_int(&self, index: u64) -> Option<i64> {
        match self.md_operand(index) {
            MdOperand::Value { value, .. } => self.constant(value)?.integer(),
            _ => None,
        }
    }

    pub fn md_value_type(&self, index: u64) -> Option<u32> {
        match self.md_operand(index) {
            MdOperand::Value { ty, .. } => Some(ty),
            _ => None,
        }
    }

    pub fn named(&self, name: &str) -> Vec<u32> {
        self.named_metadata
            .iter()
            .filter(|(key, _)| key == name)
            .flat_map(|(_, refs)| refs.clone())
            .collect()
    }

    pub fn peel_pointer(&self, ty: u32, depth: u32) -> Option<u32> {
        let mut current = ty;
        for _ in 0..depth.min(MAX_TYPE_DEPTH) {
            match self.ty(current) {
                Some(IrType::Pointer(pointee)) => current = *pointee,
                _ => return Some(current),
            }
        }
        Some(current)
    }
}
