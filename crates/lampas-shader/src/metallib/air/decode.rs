use crate::dxil::bitcode::{self, Block, Entry, Record};
use crate::error::{Error, Result};

use super::ir::*;

const MODULE_BLOCK: u32 = bitcode::MODULE_BLOCK;
const PARAMATTR_BLOCK: u32 = bitcode::PARAMATTR_BLOCK;
const PARAMATTR_GROUP_BLOCK: u32 = 10;
const CONSTANTS_BLOCK: u32 = bitcode::CONSTANTS_BLOCK;
const FUNCTION_BLOCK: u32 = bitcode::FUNCTION_BLOCK;
const VALUE_SYMTAB_BLOCK: u32 = bitcode::VALUE_SYMTAB_BLOCK;
const METADATA_BLOCK: u32 = bitcode::METADATA_BLOCK;
const METADATA_ATTACHMENT_BLOCK: u32 = bitcode::METADATA_ATTACHMENT_BLOCK;
const TYPE_BLOCK: u32 = bitcode::TYPE_BLOCK;
const STRTAB_BLOCK: u32 = 23;
const METADATA_KIND_BLOCK: u32 = 22;

const MODULE_VERSION: u32 = 1;
const MODULE_TRIPLE: u32 = 2;
const MODULE_DATALAYOUT: u32 = 3;
const MODULE_ASM: u32 = 4;
const MODULE_SECTIONNAME: u32 = 5;
const MODULE_GLOBALVAR: u32 = 7;
const MODULE_FUNCTION: u32 = 8;
const MODULE_COMDAT: u32 = 12;
const MODULE_ALIAS_OLD: u32 = 9;
const MODULE_ALIAS: u32 = 14;
const MODULE_SOURCE_FILENAME: u32 = 16;
const MODULE_IFUNC: u32 = 18;

const FUNC_DECLAREBLOCKS: u32 = 1;
const FUNC_INST_BINOP: u32 = 2;
const FUNC_INST_CAST: u32 = 3;
const FUNC_INST_GEP_OLD: u32 = 4;
const FUNC_INST_SELECT: u32 = 5;
const FUNC_INST_EXTRACTELT: u32 = 6;
const FUNC_INST_INSERTELT: u32 = 7;
const FUNC_INST_SHUFFLEVEC: u32 = 8;
const FUNC_INST_CMP: u32 = 9;
const FUNC_INST_RET: u32 = 10;
const FUNC_INST_BR: u32 = 11;
const FUNC_INST_SWITCH: u32 = 12;
const FUNC_INST_INVOKE: u32 = 13;
const FUNC_INST_UNREACHABLE: u32 = 15;
const FUNC_INST_PHI: u32 = 16;
const FUNC_INST_ALLOCA: u32 = 19;
const FUNC_INST_LOAD: u32 = 20;
const FUNC_INST_VAARG: u32 = 23;
const FUNC_INST_STORE_OLD: u32 = 24;
const FUNC_INST_EXTRACTVAL: u32 = 26;
const FUNC_INST_INSERTVAL: u32 = 27;
const FUNC_INST_CMP2: u32 = 28;
const FUNC_INST_VSELECT: u32 = 29;
const FUNC_INST_INBOUNDS_GEP_OLD: u32 = 30;
const FUNC_INST_INDIRECTBR: u32 = 31;
const FUNC_DEBUG_LOC_AGAIN: u32 = 33;
const FUNC_INST_CALL: u32 = 34;
const FUNC_DEBUG_LOC: u32 = 35;
const FUNC_INST_FENCE: u32 = 36;
const FUNC_INST_CMPXCHG_OLD: u32 = 37;
const FUNC_INST_ATOMICRMW_OLD: u32 = 38;
const FUNC_INST_RESUME: u32 = 39;
const FUNC_INST_LANDINGPAD_OLD: u32 = 40;
const FUNC_INST_LOADATOMIC: u32 = 41;
const FUNC_INST_STOREATOMIC_OLD: u32 = 42;
const FUNC_INST_GEP: u32 = 43;
const FUNC_INST_STORE: u32 = 44;
const FUNC_INST_STOREATOMIC: u32 = 45;
const FUNC_INST_CMPXCHG: u32 = 46;
const FUNC_INST_LANDINGPAD: u32 = 47;
const FUNC_INST_CLEANUPRET: u32 = 48;
const FUNC_INST_CATCHRET: u32 = 49;
const FUNC_INST_CATCHPAD: u32 = 50;
const FUNC_INST_CLEANUPPAD: u32 = 51;
const FUNC_INST_CATCHSWITCH: u32 = 52;
const FUNC_OPERAND_BUNDLE: u32 = 55;
const FUNC_INST_UNOP: u32 = 56;
const FUNC_INST_CALLBR: u32 = 57;
const FUNC_INST_FREEZE: u32 = 58;
const FUNC_INST_ATOMICRMW: u32 = 59;
const FUNC_INST_BITINSERT: u32 = 67;
const FUNC_INST_BITEXTRACT: u32 = 68;

fn malformed(message: &'static str) -> Error {
    Error::BitcodeMalformed(message)
}

fn decode_sign_rotated(value: u64) -> i64 {
    if value & 1 == 0 {
        (value >> 1) as i64
    } else {
        -((value >> 1) as i64) - 1
    }
}

fn decode_endpoint(fields: &[u64], width: u32, cursor: usize) -> Option<(RangeEndpoint, usize)> {
    if width <= 64 {
        let encoded = *fields.get(cursor)?;
        let value = decode_sign_rotated(encoded);
        return Some((
            RangeEndpoint {
                limbs: vec![value as u64],
            },
            cursor + 1,
        ));
    }
    Some((RangeEndpoint { limbs: Vec::new() }, cursor))
}

fn decode_wide_endpoint(
    fields: &[u64],
    words: usize,
    cursor: usize,
) -> Option<(RangeEndpoint, usize)> {
    let mut limbs = Vec::with_capacity(words);
    for index in 0..words {
        let encoded = *fields.get(cursor + index)?;
        limbs.push(decode_sign_rotated(encoded) as u64);
    }
    Some((RangeEndpoint { limbs }, cursor + words))
}

fn decode_constant_range_width(
    fields: &[u64],
    cursor: usize,
    width: u32,
) -> Option<(u32, RangeEndpoint, RangeEndpoint, usize)> {
    if width <= 64 {
        let (lower, next) = decode_endpoint(fields, width, cursor)?;
        let (upper, next) = decode_endpoint(fields, width, next)?;
        return Some((width, lower, upper, next));
    }
    let packed = *fields.get(cursor)?;
    let lower_words = (packed & 0xffff_ffff) as usize;
    let upper_words = (packed >> 32) as usize;
    let mut next = cursor + 1;
    let (lower, after_lower) = decode_wide_endpoint(fields, lower_words, next)?;
    next = after_lower;
    let (upper, after_upper) = decode_wide_endpoint(fields, upper_words, next)?;
    next = after_upper;
    Some((width, lower, upper, next))
}

fn decode_constant_range(
    fields: &[u64],
    cursor: usize,
) -> Option<(u32, RangeEndpoint, RangeEndpoint, usize)> {
    let width = *fields.get(cursor)? as u32;
    decode_constant_range_width(fields, cursor + 1, width)
}

fn parse_attribute_group(record: &Record, module: &mut Module) {
    let fields = &record.fields;
    if fields.len() < 2 {
        return;
    }
    let group_id = fields[0];
    let param_index = fields[1];
    let mut attributes = Vec::new();
    let mut cursor = 2usize;
    while cursor < fields.len() {
        let kind = fields[cursor];
        cursor += 1;
        match kind {
            0 => {
                if cursor < fields.len() {
                    attributes.push(Attribute::Known {
                        kind: fields[cursor],
                    });
                    cursor += 1;
                }
            }
            1 => {
                if cursor + 1 < fields.len() {
                    attributes.push(Attribute::KnownInt {
                        kind: fields[cursor],
                        value: fields[cursor + 1],
                    });
                    cursor += 2;
                }
            }
            3 | 4 => {
                let start = cursor;
                while cursor < fields.len() && fields[cursor] != 0 {
                    cursor += 1;
                }
                let key = text(&fields[start..cursor]);
                cursor += usize::from(cursor < fields.len() && fields[cursor] == 0);
                if kind == 3 {
                    attributes.push(Attribute::Text(key));
                } else {
                    let vstart = cursor;
                    while cursor < fields.len() && fields[cursor] != 0 {
                        cursor += 1;
                    }
                    let value = text(&fields[vstart..cursor]);
                    cursor += usize::from(cursor < fields.len() && fields[cursor] == 0);
                    attributes.push(Attribute::TextValue(key, value));
                }
            }
            5 | 6 => {
                let needed = usize::from(kind == 6) + 1;
                if cursor + needed <= fields.len() {
                    let attribute_kind = fields[cursor];
                    let ty = if kind == 6 {
                        Some(fields[cursor + 1] as u32)
                    } else {
                        None
                    };
                    cursor += needed;
                    attributes.push(Attribute::Typed {
                        kind: attribute_kind,
                        ty,
                    });
                }
            }
            7 => {
                if cursor + 1 < fields.len() {
                    let attribute_kind = fields[cursor];
                    cursor += 1;
                    if let Some((width, lower, upper, used)) = decode_constant_range(fields, cursor)
                    {
                        cursor = used;
                        attributes.push(Attribute::ConstantRange {
                            kind: attribute_kind,
                            width,
                            lower,
                            upper,
                        });
                    }
                }
            }
            8 => {
                if cursor + 2 < fields.len() {
                    let attribute_kind = fields[cursor];
                    cursor += 1;
                    let count = fields[cursor] as usize;
                    cursor += 1;
                    let width = fields[cursor] as u32;
                    cursor += 1;
                    let mut ranges = Vec::new();
                    for _ in 0..count {
                        let Some((width_of, lower, upper, used)) =
                            decode_constant_range_width(fields, cursor, width)
                        else {
                            break;
                        };
                        let _ = width_of;
                        cursor = used;
                        ranges.push((lower, upper));
                    }
                    if ranges.len() == count {
                        attributes.push(Attribute::ConstantRangeList {
                            kind: attribute_kind,
                            width,
                            ranges,
                        });
                    }
                }
            }
            _ => break,
        }
    }
    module.attribute_groups.insert(
        group_id,
        AttributeGroup {
            param_index,
            attributes,
        },
    );
}

pub fn text(fields: &[u64]) -> String {
    fields
        .iter()
        .filter_map(|value| u8::try_from(*value).ok())
        .map(|byte| byte as char)
        .collect()
}

fn integer_width(types: &[Type], ty: u32) -> u32 {
    match types.get(ty as usize) {
        Some(Type::Integer(width)) => *width,
        Some(Type::Vector { element, .. }) => integer_width(types, *element),
        _ => 64,
    }
}

fn is_float_type(types: &[Type], ty: u32) -> bool {
    match types.get(ty as usize) {
        Some(Type::Float | Type::Double | Type::Half | Type::BFloat) => true,
        Some(Type::Vector { element, .. }) => is_float_type(types, *element),
        _ => false,
    }
}

fn float_width(types: &[Type], ty: u32) -> u32 {
    match types.get(ty as usize) {
        Some(Type::Half) | Some(Type::BFloat) => 16,
        Some(Type::Float) => 32,
        Some(Type::Double) => 64,
        Some(Type::Fp128) | Some(Type::PpcFp128) => 128,
        Some(Type::X86Fp80) => 80,
        Some(Type::Vector { element, .. }) => float_width(types, *element),
        _ => 32,
    }
}

fn parse_types(block: &Block, types: &mut Vec<Type>) -> Result<()> {
    let mut pending_name = String::new();
    for record in block.records() {
        let ty = match record.code {
            bitcode::TYPE_NUMENTRY => continue,
            bitcode::TYPE_VOID => Type::Void,
            bitcode::TYPE_HALF => Type::Half,
            bitcode::TYPE_FLOAT => Type::Float,
            bitcode::TYPE_DOUBLE => Type::Double,
            bitcode::TYPE_METADATA => Type::Metadata,
            bitcode::TYPE_LABEL => Type::Label,
            13 => Type::X86Fp80,
            14 => Type::Fp128,
            15 => Type::PpcFp128,
            22 => Type::Token,
            23 => Type::BFloat,
            bitcode::TYPE_INTEGER => {
                Type::Integer(record.fields.first().copied().unwrap_or(0) as u32)
            }
            bitcode::TYPE_POINTER => Type::TypedPointer {
                pointee: record.fields.first().copied().unwrap_or(0) as u32,
                address_space: record.fields.get(1).copied().unwrap_or(0) as u32,
            },
            25 => Type::Pointer {
                address_space: record.fields.first().copied().unwrap_or(0) as u32,
            },
            bitcode::TYPE_VECTOR => Type::Vector {
                count: record.fields.first().copied().unwrap_or(0),
                element: record.fields.get(1).copied().unwrap_or(0) as u32,
                scalable: record.fields.get(2).copied().unwrap_or(0) != 0,
            },
            bitcode::TYPE_ARRAY => Type::Array {
                count: record.fields.first().copied().unwrap_or(0),
                element: record.fields.get(1).copied().unwrap_or(0) as u32,
            },
            bitcode::TYPE_STRUCT_ANON => Type::Struct {
                name: String::new(),
                packed: record.fields.first().copied().unwrap_or(0) != 0,
                elements: record.fields[1..]
                    .iter()
                    .map(|field| *field as u32)
                    .collect(),
                opaque: false,
            },
            bitcode::TYPE_STRUCT_NAME => {
                pending_name = text(&record.fields);
                continue;
            }
            bitcode::TYPE_STRUCT_NAMED => {
                let name = std::mem::take(&mut pending_name);
                Type::Struct {
                    name,
                    packed: record.fields.first().copied().unwrap_or(0) != 0,
                    elements: record.fields[1..]
                        .iter()
                        .map(|field| *field as u32)
                        .collect(),
                    opaque: false,
                }
            }
            bitcode::TYPE_OPAQUE => {
                let name = std::mem::take(&mut pending_name);
                Type::Struct {
                    name,
                    packed: false,
                    elements: Vec::new(),
                    opaque: true,
                }
            }
            26 => {
                let name = std::mem::take(&mut pending_name);
                let num_tys = record.fields.first().copied().unwrap_or(0) as usize;
                if record.fields.len() < num_tys + 1 {
                    return Err(malformed("target extension type is truncated"));
                }
                Type::Target {
                    name,
                    type_params: record.fields[1..num_tys + 1]
                        .iter()
                        .map(|field| *field as u32)
                        .collect(),
                    int_params: record.fields[num_tys + 1..]
                        .iter()
                        .map(|field| *field as u32)
                        .collect(),
                }
            }
            bitcode::TYPE_FUNCTION => Type::Function {
                vararg: record.fields.first().copied().unwrap_or(0) != 0,
                result: record.fields.get(1).copied().unwrap_or(0) as u32,
                params: record.fields[2..]
                    .iter()
                    .map(|field| *field as u32)
                    .collect(),
            },
            bitcode::TYPE_FUNCTION_OLD => Type::Function {
                vararg: record.fields.first().copied().unwrap_or(0) != 0,
                result: record.fields.get(2).copied().unwrap_or(0) as u32,
                params: record.fields[3..]
                    .iter()
                    .map(|field| *field as u32)
                    .collect(),
            },
            other => Type::Other(other),
        };
        types.push(ty);
    }
    Ok(())
}

fn decode_constant(record: &Record, ty: u32, types: &[Type]) -> Constant {
    match record.code {
        bitcode::CST_UNDEF => Constant::Undef,
        26 => Constant::Poison,
        bitcode::CST_NULL => Constant::Null,
        bitcode::CST_INTEGER => Constant::Integer {
            value: bitcode::signed_decode(record.fields.first().copied().unwrap_or(0)),
            width: integer_width(types, ty),
        },
        bitcode::CST_WIDE_INTEGER => {
            let width = integer_width(types, ty);
            let count = width.max(1).div_ceil(64) as usize;
            Constant::WideInteger {
                limbs: record
                    .fields
                    .iter()
                    .take(count)
                    .map(|word| bitcode::signed_decode(*word) as u64)
                    .collect(),
                width,
            }
        }
        bitcode::CST_FLOAT => Constant::Float {
            bits: record.fields.first().copied().unwrap_or(0),
            width: float_width(types, ty),
        },
        bitcode::CST_AGGREGATE => Constant::Aggregate {
            elements: record.fields.clone(),
        },
        8 => Constant::ZeroString {
            bytes: record
                .fields
                .iter()
                .filter_map(|value| u8::try_from(*value).ok())
                .collect(),
            nul: false,
        },
        9 => Constant::ZeroString {
            bytes: record
                .fields
                .iter()
                .filter_map(|value| u8::try_from(*value).ok())
                .collect(),
            nul: true,
        },
        22 => {
            let element_type = match types.get(ty as usize) {
                Some(Type::Array { element, .. }) | Some(Type::Vector { element, .. }) => *element,
                _ => 0,
            };
            Constant::Data {
                elements: record.fields.clone(),
                element_type,
            }
        }
        10 => Constant::Binop {
            opcode: record.fields.first().copied().unwrap_or(0),
            operands: [
                record.fields.get(1).copied().unwrap_or(0),
                record.fields.get(2).copied().unwrap_or(0),
            ],
            flags: record.fields.get(3).copied().unwrap_or(0),
        },
        bitcode::CST_CE_CAST => Constant::Cast {
            opcode: record.fields.first().copied().unwrap_or(0),
            operand: record.fields.get(2).copied().unwrap_or(0),
        },
        12 | 20 | 31 | 32 => {
            let mut opnum = 0usize;
            let pointee_type = if record.code != 12 || record.fields.len() % 2 == 1 {
                let id = record.fields.first().copied().unwrap_or(0) as u32;
                opnum = 1;
                id
            } else {
                0
            };
            let mut flags = 0u64;
            if record.code == 20 {
                flags = 1;
            } else if record.code == 31 || record.code == 32 {
                flags = record.fields.get(opnum).copied().unwrap_or(0);
                opnum += 1;
                if record.code == 31 {
                    let width = record.fields.get(opnum).copied().unwrap_or(0);
                    if width > 64 {
                        let lower = record.fields.get(opnum + 1).copied().unwrap_or(0) as usize;
                        opnum += 2 + lower * 2;
                    } else {
                        opnum += 3;
                    }
                }
            }
            let mut operands = Vec::new();
            while opnum + 1 < record.fields.len() {
                operands.push(record.fields[opnum + 1]);
                opnum += 2;
            }
            Constant::Gep {
                flags,
                pointee_type,
                operands,
            }
        }
        13 => Constant::Select {
            operands: [
                record.fields.first().copied().unwrap_or(0),
                record.fields.get(1).copied().unwrap_or(0),
                record.fields.get(2).copied().unwrap_or(0),
            ],
        },
        14 => Constant::ExtractElement {
            vector: record.fields.get(1).copied().unwrap_or(0),
            index: if record.fields.len() == 4 {
                record.fields[3]
            } else {
                record.fields.get(2).copied().unwrap_or(0)
            },
        },
        15 => Constant::InsertElement {
            operands: [
                record.fields.first().copied().unwrap_or(0),
                record.fields.get(1).copied().unwrap_or(0),
                record.fields.get(2).copied().unwrap_or(0),
            ],
        },
        16 => Constant::ShuffleVector {
            operands: [
                record.fields.first().copied().unwrap_or(0),
                record.fields.get(1).copied().unwrap_or(0),
                record.fields.get(2).copied().unwrap_or(0),
            ],
        },
        19 => Constant::ShuffleVector {
            operands: [
                record.fields.get(1).copied().unwrap_or(0),
                record.fields.get(2).copied().unwrap_or(0),
                record.fields.get(3).copied().unwrap_or(0),
            ],
        },
        17 => Constant::Cmp {
            predicate: record.fields.get(3).copied().unwrap_or(0),
            operands: [
                record.fields.get(1).copied().unwrap_or(0),
                record.fields.get(2).copied().unwrap_or(0),
            ],
        },
        21 => Constant::BlockAddress {
            function: record.fields.get(1).copied().unwrap_or(0),
            block: record.fields.get(2).copied().unwrap_or(0),
        },
        27 => Constant::DsoLocalEquivalent {
            value: record.fields.get(1).copied().unwrap_or(0),
        },
        29 => Constant::NoCfi {
            value: record.fields.get(1).copied().unwrap_or(0),
        },
        25 => Constant::Unop {
            opcode: record.fields.first().copied().unwrap_or(0),
            operand: record.fields.get(1).copied().unwrap_or(0),
        },
        18 | 23 | 28 | 30 => {
            let skip = usize::from(record.code == 30);
            let flags = record.fields.get(skip).copied().unwrap_or(0);
            let chars: Vec<u64> = record.fields[skip + 1..].to_vec();
            let split = chars
                .iter()
                .position(|value| *value == 0)
                .map(|pos| {
                    if pos + 1 < chars.len() && chars[pos + 1] == 0 {
                        pos + 1
                    } else {
                        pos
                    }
                })
                .unwrap_or(chars.len());
            Constant::InlineAsm {
                flags,
                asm: text(&chars[..split.min(chars.len())]),
                constraints: text(&chars[split.min(chars.len())..]),
            }
        }
        _ => Constant::Other,
    }
}

fn parse_constants(block: &Block, module: &mut Module) -> Result<()> {
    let mut current_type = module
        .types
        .iter()
        .position(|ty| matches!(ty, Type::Integer(32)))
        .map(|index| index as u32)
        .ok_or_else(|| malformed("constants block starts before i32 is declared"))?;
    for record in block.records() {
        if record.code == bitcode::CST_SETTYPE {
            current_type = record.fields.first().copied().unwrap_or(0) as u32;
            continue;
        }
        let constant = decode_constant(record, current_type, &module.types);
        module.value_kinds.push(ValueKind::Constant(constant));
        module.value_types.push(current_type);
    }
    Ok(())
}

fn read_strtab(strtab: &[u8], offset: u64, size: u64) -> String {
    let start = usize::try_from(offset).unwrap_or(usize::MAX);
    let len = usize::try_from(size).unwrap_or(0);
    strtab
        .get(start..start.saturating_add(len))
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default()
}

pub fn decode(data: &[u8]) -> Result<Module> {
    let tree = bitcode::parse(data)?;
    let mut module = Module::default();
    let mut strtab: Vec<u8> = Vec::new();
    for entry in &tree.entries {
        if let Entry::Block(block) = entry
            && block.id == STRTAB_BLOCK
        {
            for record in block.records() {
                if record.code == 1 {
                    strtab = record
                        .fields
                        .iter()
                        .filter_map(|value| u8::try_from(*value).ok())
                        .collect();
                }
            }
        }
    }
    let Some(module_block) = tree.first_block(MODULE_BLOCK) else {
        return Err(malformed("missing module block"));
    };
    for record in module_block.records() {
        match record.code {
            MODULE_VERSION => module.version = record.fields.first().copied().unwrap_or(0),
            MODULE_TRIPLE => module.triple = text(&record.fields),
            MODULE_DATALAYOUT => module.datalayout = text(&record.fields),
            MODULE_ASM => module.module_asm = text(&record.fields),
            MODULE_SOURCE_FILENAME => module.source_filename = text(&record.fields),
            MODULE_SECTIONNAME => module.sections.push(text(&record.fields)),
            MODULE_COMDAT => {
                let name = if module.version >= 2 {
                    read_strtab(
                        &strtab,
                        record.fields.get(1).copied().unwrap_or(0),
                        record.fields.get(2).copied().unwrap_or(0),
                    )
                } else {
                    text(&record.fields[1..])
                };
                module.comdats.push(name);
            }
            _ => {}
        }
    }
    for entry in &module_block.entries {
        if let Entry::Block(block) = entry {
            match block.id {
                TYPE_BLOCK => parse_types(block, &mut module.types)?,
                PARAMATTR_BLOCK => {
                    for record in block.records() {
                        if record.code == 2 {
                            module.attribute_lists.push(record.fields.clone());
                        }
                    }
                }
                PARAMATTR_GROUP_BLOCK => {
                    for record in block.records() {
                        if record.code == 3 {
                            parse_attribute_group(record, &mut module);
                        }
                    }
                }
                METADATA_KIND_BLOCK => {}
                _ => {}
            }
        }
    }
    decode_metadata(&mut module, module_block);

    let mut body_slots: Vec<u32> = Vec::new();
    for entry in &module_block.entries {
        match entry {
            Entry::Block(block) => {
                if block.id == CONSTANTS_BLOCK {
                    parse_constants(block, &mut module)?;
                }
            }
            Entry::Record(record) => {
                let fields = &record.fields;
                match record.code {
                    MODULE_FUNCTION => {
                        let (rest, name) = if module.version >= 2 {
                            (
                                2usize,
                                read_strtab(
                                    &strtab,
                                    fields.first().copied().unwrap_or(0),
                                    fields.get(1).copied().unwrap_or(0),
                                ),
                            )
                        } else {
                            (0usize, text(&fields[17..]))
                        };
                        let is_proto = fields.get(rest + 2).copied().unwrap_or(0) != 0;
                        let slot = module.value_kinds.len() as u32;
                        if !is_proto {
                            body_slots.push(slot);
                        }
                        let section = fields.get(rest + 6).copied().unwrap_or(0) as usize;
                        let comdat = fields.get(rest + 14).copied().unwrap_or(0) as usize;
                        let type_id = fields.get(rest).copied().unwrap_or(0) as u32;
                        module.globals.push(GlobalValue {
                            kind: GlobalKind::Function,
                            name,
                            type_id,
                            constant: false,
                            initializer: None,
                            linkage: fields.get(rest + 3).copied().unwrap_or(0),
                            visibility: fields.get(rest + 7).copied().unwrap_or(0),
                            unnamed_addr: fields.get(rest + 9).copied().unwrap_or(0),
                            thread_local: 0,
                            alignment: fields.get(rest + 5).copied().unwrap_or(0),
                            section: (section > 0).then(|| section - 1),
                            dll_storage: fields.get(rest + 11).copied().unwrap_or(0),
                            comdat: (comdat > 0).then(|| comdat - 1),
                            attributes: fields.get(rest + 4).copied().unwrap_or(0),
                            dso_local: fields.get(rest + 15).copied().unwrap_or(0),
                            is_proto,
                            calling_convention: fields.get(rest + 1).copied().unwrap_or(0),
                            aliasee: 0,
                            address_space: fields.get(rest + 16).copied().unwrap_or(0) as u32,
                            metadata: Vec::new(),
                        });
                        module
                            .value_kinds
                            .push(ValueKind::Global(module.globals.len() - 1));
                        module.global_slots.push(slot);
                        module
                            .value_types
                            .push(pointer_type_for(&mut module.types, type_id, 0));
                    }
                    MODULE_GLOBALVAR => {
                        let (rest, name) = if module.version >= 2 {
                            (
                                2usize,
                                read_strtab(
                                    &strtab,
                                    fields.first().copied().unwrap_or(0),
                                    fields.get(1).copied().unwrap_or(0),
                                ),
                            )
                        } else {
                            (0usize, text(&fields[15..]))
                        };
                        let slot = module.value_kinds.len() as u32;
                        let section = fields.get(rest + 5).copied().unwrap_or(0) as usize;
                        let initid = fields.get(rest + 2).copied().unwrap_or(0);
                        let comdat = if module.version >= 2 {
                            fields.get(rest + 11).copied().unwrap_or(0) as usize
                        } else {
                            0
                        };
                        let type_id = fields.get(rest).copied().unwrap_or(0) as u32;
                        let flags = fields.get(rest + 1).copied().unwrap_or(0);
                        let address_space = if flags & 2 != 0 {
                            (flags >> 2) as u32
                        } else {
                            0
                        };
                        module.globals.push(GlobalValue {
                            kind: GlobalKind::Variable,
                            name,
                            type_id,
                            constant: fields.get(rest + 1).copied().unwrap_or(0) & 1 != 0,
                            initializer: (initid > 0).then_some(initid - 1),
                            linkage: fields.get(rest + 3).copied().unwrap_or(0),
                            visibility: fields.get(rest + 6).copied().unwrap_or(0),
                            unnamed_addr: fields.get(rest + 8).copied().unwrap_or(0),
                            thread_local: fields.get(rest + 7).copied().unwrap_or(0),
                            alignment: fields.get(rest + 4).copied().unwrap_or(0),
                            section: (section > 0).then(|| section - 1),
                            dll_storage: fields.get(rest + 10).copied().unwrap_or(0),
                            comdat: (comdat > 0).then(|| comdat - 1),
                            attributes: fields.get(rest + 12).copied().unwrap_or(0),
                            dso_local: fields.get(rest + 13).copied().unwrap_or(0),
                            is_proto: initid == 0,
                            calling_convention: 0,
                            aliasee: 0,
                            address_space,
                            metadata: Vec::new(),
                        });
                        module
                            .value_kinds
                            .push(ValueKind::Global(module.globals.len() - 1));
                        module.global_slots.push(slot);
                        module.value_types.push(pointer_type_for(
                            &mut module.types,
                            type_id,
                            address_space,
                        ));
                    }
                    MODULE_ALIAS | MODULE_ALIAS_OLD | MODULE_IFUNC => {
                        let rest = if module.version >= 2 { 2usize } else { 0 };
                        let name = if module.version >= 2 {
                            read_strtab(
                                &strtab,
                                fields.first().copied().unwrap_or(0),
                                fields.get(1).copied().unwrap_or(0),
                            )
                        } else {
                            String::new()
                        };
                        let slot = module.value_kinds.len() as u32;
                        let type_id = fields.get(rest).copied().unwrap_or(0) as u32;
                        let kind = if record.code == MODULE_IFUNC {
                            GlobalKind::IFunc
                        } else {
                            GlobalKind::Alias
                        };
                        module.globals.push(GlobalValue {
                            kind,
                            name,
                            type_id,
                            constant: false,
                            initializer: None,
                            linkage: fields.get(rest + 3).copied().unwrap_or(0),
                            visibility: fields.get(rest + 4).copied().unwrap_or(0),
                            unnamed_addr: 0,
                            thread_local: 0,
                            alignment: 0,
                            section: None,
                            dll_storage: 0,
                            comdat: None,
                            attributes: 0,
                            dso_local: 0,
                            is_proto: false,
                            calling_convention: 0,
                            aliasee: fields.get(rest + 2).copied().unwrap_or(0),
                            address_space: fields.get(rest + 1).copied().unwrap_or(0) as u32,
                            metadata: Vec::new(),
                        });
                        module
                            .value_kinds
                            .push(ValueKind::Global(module.globals.len() - 1));
                        module.global_slots.push(slot);
                        module
                            .value_types
                            .push(pointer_type_for(&mut module.types, type_id, 0));
                    }
                    _ => {}
                }
            }
        }
    }

    let mut functions = Vec::new();
    let mut body_index = 0usize;
    for entry in &module_block.entries {
        let Entry::Block(block) = entry else { continue };
        if block.id != FUNCTION_BLOCK {
            continue;
        }
        let Some(&slot) = body_slots.get(body_index) else {
            return Err(malformed("function body has no matching declaration"));
        };
        body_index += 1;
        let body = decode_function(block, &mut module, slot)?;
        functions.push(body);
    }
    module.functions = functions;

    decode_attachments(&mut module, module_block);
    Ok(module)
}

fn pointer_type_for(types: &mut Vec<Type>, pointee: u32, address_space: u32) -> u32 {
    if let Some(index) = types.iter().position(|ty| {
        matches!(
            ty,
            Type::Pointer { address_space: a } if *a == address_space
        )
    }) {
        return index as u32;
    }
    if let Some(index) = types.iter().position(|ty| {
        matches!(
            ty,
            Type::TypedPointer { pointee: p, address_space: a }
                if *p == pointee && *a == address_space
        )
    }) {
        return index as u32;
    }
    types.push(Type::TypedPointer {
        pointee,
        address_space,
    });
    types.len() as u32 - 1
}

fn decode_metadata(module: &mut Module, module_block: &Block) {
    for entry in &module_block.entries {
        let Entry::Block(block) = entry else { continue };
        if block.id != METADATA_BLOCK {
            continue;
        }
        let mut records = block.records().peekable();
        while let Some(record) = records.next() {
            match record.code {
                bitcode::METADATA_NAME => {
                    let name = text(&record.fields);
                    if let Some(next) = records.next()
                        && next.code == bitcode::METADATA_NAMED_NODE
                    {
                        module.named_metadata.push((name, next.fields.clone()));
                    }
                    continue;
                }
                bitcode::METADATA_STRING => {
                    module
                        .metadata
                        .push(MetadataItem::String(text(&record.fields)));
                }
                35 => {
                    let count = record.fields.first().copied().unwrap_or(0) as usize;
                    if record.fields.len() < 1 + count {
                        continue;
                    }
                    let lengths: Vec<u64> = record.fields[1..1 + count].to_vec();
                    let chars = &record.fields[1 + count..];
                    let mut cursor = 0usize;
                    for length in lengths {
                        let end = cursor + length as usize;
                        if end > chars.len() {
                            break;
                        }
                        module
                            .metadata
                            .push(MetadataItem::String(text(&chars[cursor..end])));
                        cursor = end;
                    }
                }
                bitcode::METADATA_VALUE => {
                    module.metadata.push(MetadataItem::Value {
                        ty: record.fields.first().copied().unwrap_or(0) as u32,
                        value: record.fields.get(1).copied().unwrap_or(0),
                    });
                }
                bitcode::METADATA_NODE | bitcode::METADATA_DISTINCT_NODE => {
                    module.metadata.push(MetadataItem::Node {
                        distinct: record.code == bitcode::METADATA_DISTINCT_NODE,
                        operands: record.fields.clone(),
                    });
                }
                7..=34 | 36..=53 => {
                    module.metadata.push(MetadataItem::Node {
                        distinct: record.fields.first().copied().unwrap_or(0) & 1 != 0,
                        operands: record.fields.clone(),
                    });
                }
                _ => {}
            }
        }
    }
}

fn decode_attachments(module: &mut Module, module_block: &Block) {
    for entry in &module_block.entries {
        let Entry::Block(block) = entry else { continue };
        if block.id != METADATA_BLOCK {
            continue;
        }
        for record in block.records() {
            if record.code != 36 || record.fields.is_empty() {
                continue;
            }
            let value_id = record.fields[0] as usize;
            let mut pairs = Vec::new();
            let mut cursor = 1usize;
            while cursor + 1 < record.fields.len() {
                pairs.push((
                    record.fields[cursor] as u32,
                    record.fields[cursor + 1] as u32,
                ));
                cursor += 2;
            }
            if let Some(ValueKind::Global(global_index)) = module.value_kinds.get(value_id)
                && let Some(global) = module.globals.get_mut(*global_index)
            {
                global.metadata = pairs;
            }
        }
    }
}

struct Decoder<'a> {
    types: &'a mut Vec<Type>,
    value_types: &'a mut Vec<u32>,
    value_kinds: &'a mut Vec<ValueKind>,
    version: u64,
    next: u32,
}

impl<'a> Decoder<'a> {
    fn value(&mut self, fields: &[u64], slot: &mut usize) -> Result<(u32, u32)> {
        if *slot >= fields.len() {
            return Err(malformed("operand is truncated"));
        }
        let encoded = fields[*slot];
        *slot += 1;
        let absolute = if self.version >= 1 {
            (self.next as i64 - encoded as i64).max(0) as u32
        } else {
            encoded as u32
        };
        if absolute < self.next {
            let ty = self
                .value_types
                .get(absolute as usize)
                .copied()
                .unwrap_or(0);
            return Ok((absolute, ty));
        }
        if *slot >= fields.len() {
            return Err(malformed("forward reference misses its type"));
        }
        let ty = fields[*slot] as u32;
        *slot += 1;
        Ok((absolute, ty))
    }

    fn plain(&mut self, fields: &[u64], slot: &mut usize) -> Result<u32> {
        Ok(self.value(fields, slot)?.0)
    }

    fn phi_value(&self, fields: &[u64], slot: usize) -> Result<u32> {
        if slot >= fields.len() {
            return Err(malformed("phi operand is truncated"));
        }
        let signed = bitcode::signed_decode(fields[slot]);
        let absolute = if self.version >= 1 {
            (self.next as i64 - signed).max(0) as u32
        } else {
            signed.max(0) as u32
        };
        Ok(absolute)
    }

    fn register_result(&mut self, ty: u32) -> u32 {
        self.value_kinds.push(ValueKind::Instruction);
        self.value_types.push(ty);
        self.next += 1;
        self.next - 1
    }
}

fn decode_function(block: &Block, module: &mut Module, slot: u32) -> Result<FunctionBody> {
    let global_index = match module.value_kinds.get(slot as usize) {
        Some(ValueKind::Global(index)) => *index,
        _ => return Err(malformed("function body slot is not a function")),
    };
    let type_id = module
        .globals
        .get(global_index)
        .map(|global| global.type_id)
        .unwrap_or(0);
    let arg_types = match module.types.get(type_id as usize) {
        Some(Type::Function { params, .. }) => params.clone(),
        _ => Vec::new(),
    };
    let first_local = module.value_types.len() as u32;
    for ty in &arg_types {
        module.value_kinds.push(ValueKind::Argument);
        module.value_types.push(*ty);
    }
    let mut body = FunctionBody {
        slot,
        first_local,
        instructions: Vec::new(),
        instruction_values: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    let mut bundles: Vec<(u64, Vec<u32>)> = Vec::new();
    for entry in &block.entries {
        match entry {
            Entry::Block(sub) => match sub.id {
                CONSTANTS_BLOCK => parse_constants(sub, module)?,
                VALUE_SYMTAB_BLOCK => {
                    for record in sub.records() {
                        match record.code {
                            1 => {
                                if let Some(id) = record.fields.first() {
                                    body.value_names
                                        .push((*id as u32, text(&record.fields[1..])));
                                }
                            }
                            2 => {
                                if let Some(id) = record.fields.first() {
                                    body.block_names
                                        .push((*id as u32, text(&record.fields[1..])));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                METADATA_ATTACHMENT_BLOCK | METADATA_BLOCK | 18 => {}
                _ => {}
            },
            Entry::Record(record) => {
                if record.code == FUNC_DECLAREBLOCKS {
                    continue;
                }
                if matches!(
                    record.code,
                    FUNC_DEBUG_LOC | FUNC_DEBUG_LOC_AGAIN | 61..=66 | 3
                ) {
                    if record.code == 3 {
                        return Err(malformed("blockaddress users are not supported"));
                    }
                    continue;
                }
                let next = module.value_types.len() as u32;
                let mut decoder = Decoder {
                    types: &mut module.types,
                    value_types: &mut module.value_types,
                    value_kinds: &mut module.value_kinds,
                    version: module.version,
                    next,
                };
                let outcome = decode_instruction(record, &mut decoder, &mut bundles)?;
                let Some((instruction, result_ty)) = outcome else {
                    continue;
                };
                let value = result_ty.map(|ty| decoder.register_result(ty));
                body.instructions.push(instruction);
                body.instruction_values.push(value);
            }
        }
    }
    Ok(body)
}

type Decoded = (Instruction, Option<u32>);

fn decode_instruction(
    record: &Record,
    d: &mut Decoder,
    bundles: &mut Vec<(u64, Vec<u32>)>,
) -> Result<Option<Decoded>> {
    let fields = &record.fields;
    let mut slot = 0usize;
    let decoded: Decoded = match record.code {
        FUNC_INST_BINOP => {
            let (lhs, lhs_ty) = d.value(fields, &mut slot)?;
            let rhs = d.plain(fields, &mut slot)?;
            let opcode = fields.get(slot).copied().unwrap_or(0);
            slot += 1;
            let flags = fields.get(slot).copied().unwrap_or(0);
            (
                Instruction::Binop {
                    kind: decode_binop(opcode, is_float_type(d.types, lhs_ty)),
                    flags,
                    result_type: lhs_ty,
                    operands: [lhs, rhs],
                },
                Some(lhs_ty),
            )
        }
        FUNC_INST_UNOP => {
            let (operand, ty) = d.value(fields, &mut slot)?;
            let opcode = fields.get(slot).copied().unwrap_or(0);
            slot += 1;
            let flags = fields.get(slot).copied().unwrap_or(0);
            (
                Instruction::Unop {
                    opcode,
                    flags,
                    result_type: ty,
                    operand,
                },
                Some(ty),
            )
        }
        FUNC_INST_CAST => {
            let (operand, source_ty) = d.value(fields, &mut slot)?;
            let result_ty = fields.get(slot).copied().unwrap_or(0) as u32;
            slot += 1;
            let opcode = fields.get(slot).copied().unwrap_or(0);
            slot += 1;
            let flags = fields.get(slot).copied().unwrap_or(0);
            (
                Instruction::Cast {
                    opcode,
                    flags,
                    source_ty,
                    operand,
                    result_ty,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_GEP | FUNC_INST_GEP_OLD | FUNC_INST_INBOUNDS_GEP_OLD => {
            let (flags, pointee_ty) = if record.code == FUNC_INST_GEP {
                let flags = fields.first().copied().unwrap_or(0);
                let ty = fields.get(1).copied().unwrap_or(0) as u32;
                slot = 2;
                (flags, ty)
            } else {
                (u64::from(record.code == FUNC_INST_INBOUNDS_GEP_OLD), 0)
            };
            let (base, base_ty) = d.value(fields, &mut slot)?;
            let pointee_ty = if pointee_ty == 0 {
                match d.types.get(base_ty as usize) {
                    Some(Type::TypedPointer { pointee, .. }) => *pointee,
                    _ => 0,
                }
            } else {
                pointee_ty
            };
            let mut operands = vec![base];
            while slot < fields.len() {
                operands.push(d.plain(fields, &mut slot)?);
            }
            let result_ty = pointer_type_for(d.types, pointee_ty, 0);
            (
                Instruction::Gep {
                    flags,
                    pointee_ty,
                    result_type: result_ty,
                    operands,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_EXTRACTVAL => {
            let (aggregate, aggregate_ty) = d.value(fields, &mut slot)?;
            let indices: Vec<u64> = fields[slot..].to_vec();
            let mut result_ty = aggregate_ty;
            for index in &indices {
                result_ty = match d.types.get(result_ty as usize) {
                    Some(Type::Struct { elements, .. }) => {
                        elements.get(*index as usize).copied().unwrap_or(result_ty)
                    }
                    Some(Type::Array { element, .. }) => *element,
                    _ => result_ty,
                };
            }
            (
                Instruction::ExtractValue {
                    aggregate,
                    indices,
                    result_ty,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_INSERTVAL => {
            let (aggregate, aggregate_ty) = d.value(fields, &mut slot)?;
            let inserted = d.plain(fields, &mut slot)?;
            let indices: Vec<u64> = fields[slot..].to_vec();
            (
                Instruction::InsertValue {
                    aggregate,
                    inserted,
                    indices,
                    result_ty: aggregate_ty,
                },
                Some(aggregate_ty),
            )
        }
        FUNC_INST_SELECT | FUNC_INST_VSELECT => {
            let (true_value, ty) = d.value(fields, &mut slot)?;
            let false_value = d.plain(fields, &mut slot)?;
            let cond = d.plain(fields, &mut slot)?;
            let flags = fields.get(slot).copied().unwrap_or(0);
            (
                Instruction::Select {
                    cond,
                    true_value,
                    false_value,
                    result_ty: ty,
                    flags,
                },
                Some(ty),
            )
        }
        FUNC_INST_EXTRACTELT => {
            let (vector, vector_ty) = d.value(fields, &mut slot)?;
            let index = d.plain(fields, &mut slot)?;
            let result_ty = match d.types.get(vector_ty as usize) {
                Some(Type::Vector { element, .. }) => *element,
                _ => vector_ty,
            };
            (
                Instruction::ExtractElement {
                    vector,
                    index,
                    result_ty,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_INSERTELT => {
            let (vector, vector_ty) = d.value(fields, &mut slot)?;
            let element = d.plain(fields, &mut slot)?;
            let index = d.plain(fields, &mut slot)?;
            (
                Instruction::InsertElement {
                    vector,
                    element,
                    index,
                    result_ty: vector_ty,
                },
                Some(vector_ty),
            )
        }
        FUNC_INST_BITINSERT => {
            let (first, ty) = d.value(fields, &mut slot)?;
            let second = d.plain(fields, &mut slot)?;
            let third = d.plain(fields, &mut slot)?;
            (
                Instruction::BitInsert {
                    operands: [first, second, third],
                    result_ty: ty,
                },
                Some(ty),
            )
        }
        FUNC_INST_BITEXTRACT => {
            let result_ty = fields.first().copied().unwrap_or(0) as u32;
            slot = 1;
            let first = d.plain(fields, &mut slot)?;
            let second = d.plain(fields, &mut slot)?;
            (
                Instruction::BitExtract {
                    operands: [first, second],
                    result_ty,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_SHUFFLEVEC => {
            let (first, vector_ty) = d.value(fields, &mut slot)?;
            let second = d.plain(fields, &mut slot)?;
            let mask = d.plain(fields, &mut slot)?;
            (
                Instruction::ShuffleVector {
                    first,
                    second,
                    mask,
                    result_ty: vector_ty,
                },
                Some(vector_ty),
            )
        }
        FUNC_INST_CMP | FUNC_INST_CMP2 => {
            let (lhs, ty) = d.value(fields, &mut slot)?;
            let rhs = d.plain(fields, &mut slot)?;
            let predicate = fields.get(slot).copied().unwrap_or(0);
            slot += 1;
            let flags = fields.get(slot).copied().unwrap_or(0);
            let floating = is_float_type(d.types, ty);
            let result_ty = scalar_bool(d.types, ty);
            (
                Instruction::Cmp {
                    predicate,
                    flags,
                    operands: [lhs, rhs],
                    operand_ty: ty,
                    result_ty,
                    floating,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_RET => {
            let operand = if fields.is_empty() {
                None
            } else {
                Some(d.plain(fields, &mut slot)?)
            };
            (Instruction::Ret { operand }, None)
        }
        FUNC_INST_BR => {
            if fields.len() == 1 {
                (
                    Instruction::Br {
                        targets: vec![fields[0] as u32],
                        condition: None,
                    },
                    None,
                )
            } else {
                let cond = if d.version >= 1 {
                    (d.next as i64 - fields[2] as i64).max(0) as u32
                } else {
                    fields[2] as u32
                };
                (
                    Instruction::Br {
                        targets: vec![fields[0] as u32, fields[1] as u32],
                        condition: Some(cond),
                    },
                    None,
                )
            }
        }
        FUNC_INST_SWITCH => {
            if fields.len() < 3 {
                return Err(malformed("switch record is truncated"));
            }
            let condition = if d.version >= 1 {
                (d.next as i64 - fields[1] as i64).max(0) as u32
            } else {
                fields[1] as u32
            };
            let default = fields[2] as u32;
            let mut cases = Vec::new();
            let mut index = 3usize;
            while index + 1 < fields.len() {
                let case_value = if d.version >= 1 {
                    (d.next as i64 - fields[index] as i64).max(0) as u32
                } else {
                    fields[index] as u32
                };
                cases.push((case_value, fields[index + 1] as u32));
                index += 2;
            }
            (
                Instruction::Switch {
                    condition,
                    default,
                    cases,
                },
                None,
            )
        }
        FUNC_INST_INDIRECTBR => {
            let address = if d.version >= 1 {
                (d.next as i64 - fields.get(1).copied().unwrap_or(0) as i64).max(0) as u32
            } else {
                fields.get(1).copied().unwrap_or(0) as u32
            };
            (
                Instruction::IndirectBr {
                    address,
                    targets: fields
                        .get(2..)
                        .unwrap_or(&[])
                        .iter()
                        .map(|target| *target as u32)
                        .collect(),
                },
                None,
            )
        }
        FUNC_INST_INVOKE => {
            if fields.len() < 4 {
                return Err(malformed("invoke record is truncated"));
            }
            let ccinfo = fields[1];
            let normal = fields[2] as u32;
            let unwind = fields[3] as u32;
            slot = 4;
            let function_ty = if (ccinfo >> 13) & 1 != 0 {
                let ty = fields.get(slot).copied().unwrap_or(0) as u32;
                slot += 1;
                ty
            } else {
                0
            };
            let (callee, callee_ty) = d.value(fields, &mut slot)?;
            let function_ty = if function_ty == 0 {
                match d.types.get(callee_ty as usize) {
                    Some(Type::TypedPointer { pointee, .. }) => *pointee,
                    _ => callee_ty,
                }
            } else {
                function_ty
            };
            let (param_count, vararg) = match d.types.get(function_ty as usize) {
                Some(Type::Function { params, vararg, .. }) => (params.len(), *vararg),
                _ => (0, false),
            };
            let mut args = Vec::new();
            for _ in 0..param_count {
                if slot >= fields.len() {
                    break;
                }
                args.push(d.plain(fields, &mut slot)?);
            }
            let mut varargs = Vec::new();
            if vararg {
                while slot < fields.len() {
                    varargs.push(d.plain(fields, &mut slot)?);
                }
            }
            let _ = std::mem::take(bundles);
            let result_ty = match d.types.get(function_ty as usize) {
                Some(Type::Function { result, .. }) => *result,
                _ => 0,
            };
            let void = d
                .types
                .get(result_ty as usize)
                .is_some_and(|ty| ty.is_void());
            (
                Instruction::Invoke {
                    calling_convention: ccinfo & 0x1fff,
                    normal,
                    unwind,
                    function_ty,
                    callee,
                    args,
                    varargs,
                    attributes: fields[0],
                },
                (!void).then_some(result_ty),
            )
        }
        FUNC_INST_RESUME => {
            let operand = d.plain(fields, &mut slot)?;
            (Instruction::Resume { operand }, None)
        }
        FUNC_INST_UNREACHABLE => (Instruction::Unreachable, None),
        FUNC_INST_PHI => {
            let ty = fields.first().copied().unwrap_or(0) as u32;
            let count = (fields.len().saturating_sub(1)) / 2;
            let mut incoming = Vec::new();
            for index in 0..count {
                let value = d.phi_value(fields, index * 2 + 1)?;
                incoming.push((value, fields[index * 2 + 2] as u32));
            }
            let flags = if fields.len().is_multiple_of(2) {
                fields.last().copied().unwrap_or(0)
            } else {
                0
            };
            (
                Instruction::Phi {
                    result_ty: ty,
                    flags,
                    incoming,
                },
                Some(ty),
            )
        }
        FUNC_INST_LANDINGPAD | FUNC_INST_LANDINGPAD_OLD => {
            let ty = fields.first().copied().unwrap_or(0) as u32;
            slot = 1;
            if record.code == FUNC_INST_LANDINGPAD_OLD {
                let _ = d.value(fields, &mut slot)?;
            }
            let cleanup = fields.get(slot).copied().unwrap_or(0) != 0;
            slot += 1;
            let clause_count = fields.get(slot).copied().unwrap_or(0) as usize;
            slot += 1;
            let mut clauses = Vec::new();
            for _ in 0..clause_count {
                let clause_type = fields.get(slot).copied().unwrap_or(0);
                slot += 1;
                if slot >= fields.len() {
                    break;
                }
                let value = d.plain(fields, &mut slot)?;
                clauses.push((clause_type, value));
            }
            (
                Instruction::LandingPad {
                    result_ty: ty,
                    cleanup,
                    clauses,
                },
                Some(ty),
            )
        }
        FUNC_INST_ALLOCA => {
            if fields.len() < 4 {
                return Err(malformed("alloca record is truncated"));
            }
            let ty = fields[0] as u32;
            let allocated = if (fields[3] >> 6) & 1 != 0 {
                ty
            } else {
                match d.types.get(ty as usize) {
                    Some(Type::TypedPointer { pointee, .. }) => *pointee,
                    _ => ty,
                }
            };
            let packed = fields[3];
            let result_ty = pointer_type_for(
                d.types,
                allocated,
                fields.get(4).copied().unwrap_or(0) as u32,
            );
            (
                Instruction::Alloca {
                    ty: allocated,
                    size_ty: fields[1] as u32,
                    size: fields[2],
                    alignment: (packed & 0x1f) | (((packed >> 8) & 0x7) << 5),
                    in_alloca: (packed >> 5) & 1 != 0,
                    swift_error: (packed >> 7) & 1 != 0,
                    address_space: fields.get(4).copied().unwrap_or(0),
                    result_ty,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_LOAD | FUNC_INST_LOADATOMIC => {
            let atomic = record.code == FUNC_INST_LOADATOMIC;
            let (pointer, _) = d.value(fields, &mut slot)?;
            let result_ty = fields.get(slot).copied().unwrap_or(0) as u32;
            slot += 1;
            let alignment = fields.get(slot).copied().unwrap_or(0);
            let volatile = fields.get(slot + 1).copied().unwrap_or(0) != 0;
            let (ordering, syncscope) = if atomic {
                (
                    fields.get(slot + 2).copied().unwrap_or(0),
                    fields.get(slot + 3).copied().unwrap_or(0),
                )
            } else {
                (0, 0)
            };
            (
                Instruction::Load {
                    result_ty,
                    pointer,
                    alignment,
                    volatile,
                    ordering,
                    syncscope,
                },
                Some(result_ty),
            )
        }
        FUNC_INST_STORE
        | FUNC_INST_STORE_OLD
        | FUNC_INST_STOREATOMIC
        | FUNC_INST_STOREATOMIC_OLD => {
            let atomic = matches!(
                record.code,
                FUNC_INST_STOREATOMIC | FUNC_INST_STOREATOMIC_OLD
            );
            let (pointer, _) = d.value(fields, &mut slot)?;
            let value = d.plain(fields, &mut slot)?;
            let alignment = fields.get(slot).copied().unwrap_or(0);
            let volatile = fields.get(slot + 1).copied().unwrap_or(0) != 0;
            let (ordering, syncscope) = if atomic {
                (
                    fields.get(slot + 2).copied().unwrap_or(0),
                    fields.get(slot + 3).copied().unwrap_or(0),
                )
            } else {
                (0, 0)
            };
            (
                Instruction::Store {
                    value,
                    pointer,
                    alignment,
                    volatile,
                    ordering,
                    syncscope,
                },
                None,
            )
        }
        FUNC_INST_CMPXCHG | FUNC_INST_CMPXCHG_OLD => {
            let (pointer, _) = d.value(fields, &mut slot)?;
            let (comparison, value_ty) = if record.code == FUNC_INST_CMPXCHG {
                d.value(fields, &mut slot)?
            } else {
                (d.plain(fields, &mut slot)?, 0)
            };
            let value = d.plain(fields, &mut slot)?;
            let result_ty = cmpxchg_result(d.types, value_ty);
            (
                Instruction::CmpXchg {
                    pointer,
                    comparison,
                    value,
                    value_ty,
                    volatile: fields.get(slot).copied().unwrap_or(0) != 0,
                    success_ordering: fields.get(slot + 1).copied().unwrap_or(0),
                    syncscope: fields.get(slot + 2).copied().unwrap_or(0),
                    failure_ordering: fields.get(slot + 3).copied().unwrap_or(0),
                    weak: fields.get(slot + 4).copied().unwrap_or(0) != 0,
                    alignment: fields.get(slot + 5).copied().unwrap_or(0),
                },
                Some(result_ty),
            )
        }
        FUNC_INST_ATOMICRMW | FUNC_INST_ATOMICRMW_OLD => {
            let (pointer, _) = d.value(fields, &mut slot)?;
            let (value, value_ty) = if record.code == FUNC_INST_ATOMICRMW {
                d.value(fields, &mut slot)?
            } else {
                let val = d.plain(fields, &mut slot)?;
                (val, d.value_types.get(val as usize).copied().unwrap_or(0))
            };
            (
                Instruction::AtomicRmw {
                    operation: fields.get(slot).copied().unwrap_or(0),
                    pointer,
                    value,
                    value_ty,
                    volatile: fields.get(slot + 1).copied().unwrap_or(0) != 0,
                    ordering: fields.get(slot + 2).copied().unwrap_or(0),
                    syncscope: fields.get(slot + 3).copied().unwrap_or(0),
                    alignment: fields.get(slot + 4).copied().unwrap_or(0),
                },
                Some(value_ty),
            )
        }
        FUNC_INST_FENCE => (
            Instruction::Fence {
                ordering: fields.first().copied().unwrap_or(0),
                syncscope: fields.get(1).copied().unwrap_or(0),
            },
            None,
        ),
        FUNC_INST_CALL => {
            if fields.len() < 3 {
                return Err(malformed("call record is truncated"));
            }
            let ccinfo = fields[1];
            slot = 2;
            let fast_math = if (ccinfo >> 17) & 1 != 0 {
                let flags = fields.get(slot).copied().unwrap_or(0);
                slot += 1;
                flags
            } else {
                0
            };
            let function_ty = if (ccinfo >> 15) & 1 != 0 {
                let ty = fields.get(slot).copied().unwrap_or(0) as u32;
                slot += 1;
                ty
            } else {
                0
            };
            let (callee, callee_ty) = d.value(fields, &mut slot)?;
            let function_ty = if function_ty == 0 {
                match d.types.get(callee_ty as usize) {
                    Some(Type::TypedPointer { pointee, .. }) => *pointee,
                    _ => callee_ty,
                }
            } else {
                function_ty
            };
            let (param_count, vararg) = match d.types.get(function_ty as usize) {
                Some(Type::Function { params, vararg, .. }) => (params.len(), *vararg),
                _ => (0, false),
            };
            let mut args = Vec::new();
            for _ in 0..param_count {
                if slot >= fields.len() {
                    break;
                }
                args.push(d.plain(fields, &mut slot)?);
            }
            let mut varargs = Vec::new();
            if vararg {
                while slot < fields.len() {
                    varargs.push(d.plain(fields, &mut slot)?);
                }
            }
            let tail_kind = if ccinfo & (1 << 14) != 0 {
                2
            } else if ccinfo & (1 << 16) != 0 {
                3
            } else {
                ccinfo & 1
            };
            let _ = std::mem::take(bundles);
            let result_ty = match d.types.get(function_ty as usize) {
                Some(Type::Function { result, .. }) => *result,
                _ => 0,
            };
            let void = d
                .types
                .get(result_ty as usize)
                .is_some_and(|ty| ty.is_void());
            (
                Instruction::Call {
                    calling_convention: (ccinfo >> 1) & 0x7ff,
                    tail_kind,
                    fast_math,
                    function_ty,
                    callee,
                    args,
                    varargs,
                    attributes: fields[0],
                },
                (!void).then_some(result_ty),
            )
        }
        FUNC_INST_CALLBR => {
            if fields.len() < 4 {
                return Err(malformed("callbr record is truncated"));
            }
            let ccinfo = fields[1];
            let default_dest = fields[2] as u32;
            let indirect_count = fields[3] as usize;
            slot = 4;
            let mut indirect = Vec::new();
            for _ in 0..indirect_count {
                if slot < fields.len() {
                    indirect.push(fields[slot] as u32);
                    slot += 1;
                }
            }
            let function_ty = if (ccinfo >> 15) & 1 != 0 {
                let ty = fields.get(slot).copied().unwrap_or(0) as u32;
                slot += 1;
                ty
            } else {
                0
            };
            let (callee, callee_ty) = d.value(fields, &mut slot)?;
            let function_ty = if function_ty == 0 {
                match d.types.get(callee_ty as usize) {
                    Some(Type::TypedPointer { pointee, .. }) => *pointee,
                    _ => callee_ty,
                }
            } else {
                function_ty
            };
            let param_count = match d.types.get(function_ty as usize) {
                Some(Type::Function { params, .. }) => params.len(),
                _ => 0,
            };
            let mut args = Vec::new();
            for _ in 0..param_count {
                if slot >= fields.len() {
                    break;
                }
                args.push(d.plain(fields, &mut slot)?);
            }
            let result_ty = match d.types.get(function_ty as usize) {
                Some(Type::Function { result, .. }) => *result,
                _ => 0,
            };
            let void = d
                .types
                .get(result_ty as usize)
                .is_some_and(|ty| ty.is_void());
            (
                Instruction::CallBr {
                    calling_convention: (ccinfo >> 1) & 0x7ff,
                    default_dest,
                    indirect,
                    function_ty,
                    callee,
                    args,
                    attributes: fields[0],
                },
                (!void).then_some(result_ty),
            )
        }
        FUNC_INST_VAARG => {
            let list = if d.version >= 1 {
                (d.next as i64 - fields.get(1).copied().unwrap_or(0) as i64).max(0) as u32
            } else {
                fields.get(1).copied().unwrap_or(0) as u32
            };
            let result_ty = fields.get(2).copied().unwrap_or(0) as u32;
            (Instruction::VaArg { list, result_ty }, Some(result_ty))
        }
        FUNC_INST_FREEZE => {
            let (operand, ty) = d.value(fields, &mut slot)?;
            (
                Instruction::Freeze {
                    operand,
                    result_ty: ty,
                },
                Some(ty),
            )
        }
        FUNC_INST_CLEANUPPAD | FUNC_INST_CATCHPAD => {
            let parent = d.plain(fields, &mut slot)?;
            let count = fields.get(slot).copied().unwrap_or(0) as usize;
            slot += 1;
            let mut args = Vec::new();
            for _ in 0..count {
                if slot >= fields.len() {
                    break;
                }
                args.push(d.plain(fields, &mut slot)?);
            }
            let token = token_type(d.types);
            (
                Instruction::CatchPad {
                    catch: record.code == FUNC_INST_CATCHPAD,
                    parent,
                    args,
                },
                Some(token),
            )
        }
        FUNC_INST_CLEANUPRET => {
            let pad = relative(d, fields.first().copied().unwrap_or(0));
            (
                Instruction::CleanupRet {
                    pad,
                    unwind: fields.get(1).map(|target| *target as u32),
                },
                None,
            )
        }
        FUNC_INST_CATCHRET => {
            let pad = relative(d, fields.first().copied().unwrap_or(0));
            (
                Instruction::CatchRet {
                    pad,
                    target: fields.get(1).copied().unwrap_or(0) as u32,
                },
                None,
            )
        }
        FUNC_INST_CATCHSWITCH => {
            let parent = relative(d, fields.first().copied().unwrap_or(0));
            let count = fields.get(1).copied().unwrap_or(0) as usize;
            let mut handlers = Vec::new();
            for index in 0..count {
                if let Some(handler) = fields.get(2 + index) {
                    handlers.push(*handler as u32);
                }
            }
            let token = token_type(d.types);
            (
                Instruction::CatchSwitch {
                    parent,
                    handlers,
                    unwind: fields.get(2 + count).map(|target| *target as u32),
                },
                Some(token),
            )
        }
        FUNC_OPERAND_BUNDLE => {
            let tag = fields.first().copied().unwrap_or(0);
            let mut values = Vec::new();
            slot = 1;
            while slot < fields.len() {
                if fields[slot] == 0x8000_0000 {
                    slot += 2;
                    continue;
                }
                values.push(d.plain(fields, &mut slot)?);
            }
            bundles.push((tag, values));
            return Ok(None);
        }
        other => (Instruction::Unknown { code: other }, None),
    };
    Ok(Some(decoded))
}

fn relative(d: &Decoder, encoded: u64) -> u32 {
    if d.version >= 1 {
        (d.next as i64 - encoded as i64).max(0) as u32
    } else {
        encoded as u32
    }
}

fn scalar_bool(types: &mut Vec<Type>, operand_ty: u32) -> u32 {
    let i1 = integer_type(types, 1);
    match types.get(operand_ty as usize) {
        Some(Type::Vector {
            count, scalable, ..
        }) => {
            let count = *count;
            let scalable = *scalable;
            vector_type(types, count, i1, scalable)
        }
        _ => i1,
    }
}

fn integer_type(types: &mut Vec<Type>, width: u32) -> u32 {
    if let Some(index) = types
        .iter()
        .position(|ty| matches!(ty, Type::Integer(w) if *w == width))
    {
        return index as u32;
    }
    types.push(Type::Integer(width));
    types.len() as u32 - 1
}

fn vector_type(types: &mut Vec<Type>, count: u64, element: u32, scalable: bool) -> u32 {
    types.push(Type::Vector {
        count,
        element,
        scalable,
    });
    types.len() as u32 - 1
}

fn token_type(types: &mut Vec<Type>) -> u32 {
    if let Some(index) = types.iter().position(|ty| matches!(ty, Type::Token)) {
        return index as u32;
    }
    types.push(Type::Token);
    types.len() as u32 - 1
}

fn cmpxchg_result(types: &mut Vec<Type>, value_ty: u32) -> u32 {
    let i1 = integer_type(types, 1);
    types.push(Type::Struct {
        name: String::new(),
        packed: false,
        elements: vec![value_ty, i1],
        opaque: false,
    });
    types.len() as u32 - 1
}
