use std::collections::BTreeMap;

use crate::access::{AccessSet, Binding, BindingAccess, BindingClass};

use super::mnemonics::mnemonic;
use super::operand::{Operand, parse_instruction};
use super::trace::{Container, Instruction, OP_CUSTOMDATA, is_declaration, parse_instructions};

const OPERAND_TYPE_RESOURCE: u32 = 7;
const OPERAND_TYPE_CONSTANT_BUFFER: u32 = 8;
const OPERAND_TYPE_UNORDERED_ACCESS_VIEW: u32 = 30;

const OPCODE_DCL_RESOURCE: u16 = 88;
const OPCODE_DCL_CONSTANT_BUFFER: u16 = 89;
const OPCODE_DCL_UAV_TYPED: u16 = 156;
const OPCODE_DCL_UAV_RAW: u16 = 157;
const OPCODE_DCL_UAV_STRUCTURED: u16 = 158;
const OPCODE_DCL_RESOURCE_RAW: u16 = 161;
const OPCODE_DCL_RESOURCE_STRUCTURED: u16 = 162;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Site {
    pub(crate) start: usize,
    pub(crate) binding: Binding,
    pub(crate) access: BindingAccess,
}

pub(crate) struct Analysis {
    pub(crate) access: AccessSet,
    pub(crate) sites: Vec<Site>,
}

#[derive(Clone, Copy)]
struct Origin {
    space: u32,
}

#[derive(Default)]
struct Declarations {
    constant_buffers: BTreeMap<u32, Origin>,
    shader_resources: BTreeMap<u32, Origin>,
    unordered_access: BTreeMap<u32, Origin>,
}

struct DeclaredOperand {
    register_type: u32,
    indices: Vec<u32>,
    next: usize,
}

enum Resolved {
    NotBinding,
    Binding {
        class: BindingClass,
        space: u32,
        register: u32,
    },
    Unresolved,
}

fn is_write(name: &str) -> bool {
    name.starts_with("store_") || name.starts_with("atomic_") || name.starts_with("imm_atomic_")
}

fn declared_operand(tokens: &[u32], instruction: &Instruction) -> Option<DeclaredOperand> {
    let end = instruction.start + instruction.len;
    let mut cursor = instruction.operand_start;
    let header = *tokens.get(cursor).filter(|_| cursor < end)?;
    cursor += 1;
    if header & 0x8000_0000 != 0 {
        loop {
            let value = *tokens.get(cursor).filter(|_| cursor < end)?;
            cursor += 1;
            if value & 0x8000_0000 == 0 {
                break;
            }
        }
    }
    let register_type = (header >> 12) & 0xff;
    let dimension = (header >> 20) & 3;
    let mut indices = Vec::with_capacity(dimension as usize);
    for axis in 0..dimension {
        let representation = (header >> (22 + 3 * axis)) & 7;
        let words = match representation {
            0 | 3 => 1usize,
            1 | 4 => 2usize,
            _ => return None,
        };
        indices.push(*tokens.get(cursor).filter(|_| cursor < end)?);
        cursor = cursor.checked_add(words)?;
    }
    Some(DeclaredOperand {
        register_type,
        indices,
        next: cursor - instruction.operand_start,
    })
}

fn collect_declarations(tokens: &[u32], instructions: &[Instruction]) -> Declarations {
    let mut declarations = Declarations::default();
    for instruction in instructions {
        let opcode = instruction.opcode;
        if !matches!(
            opcode,
            OPCODE_DCL_CONSTANT_BUFFER
                | OPCODE_DCL_RESOURCE
                | OPCODE_DCL_RESOURCE_RAW
                | OPCODE_DCL_RESOURCE_STRUCTURED
                | OPCODE_DCL_UAV_TYPED
                | OPCODE_DCL_UAV_RAW
                | OPCODE_DCL_UAV_STRUCTURED
        ) {
            continue;
        }
        let Some(declared) = declared_operand(tokens, instruction) else {
            continue;
        };
        if declared.indices.len() != 3 {
            continue;
        }
        let logical = declared.indices[0];
        let field = |extra: usize| -> u32 {
            tokens
                .get(instruction.operand_start + declared.next + extra)
                .copied()
                .unwrap_or(0)
        };
        let (table, space) = match opcode {
            OPCODE_DCL_CONSTANT_BUFFER
                if declared.register_type == OPERAND_TYPE_CONSTANT_BUFFER =>
            {
                (&mut declarations.constant_buffers, field(1))
            }
            OPCODE_DCL_RESOURCE if declared.register_type == OPERAND_TYPE_RESOURCE => {
                (&mut declarations.shader_resources, field(1))
            }
            OPCODE_DCL_RESOURCE_RAW if declared.register_type == OPERAND_TYPE_RESOURCE => {
                (&mut declarations.shader_resources, field(0))
            }
            OPCODE_DCL_RESOURCE_STRUCTURED if declared.register_type == OPERAND_TYPE_RESOURCE => {
                (&mut declarations.shader_resources, field(1))
            }
            OPCODE_DCL_UAV_RAW if declared.register_type == OPERAND_TYPE_UNORDERED_ACCESS_VIEW => {
                (&mut declarations.unordered_access, field(0))
            }
            OPCODE_DCL_UAV_TYPED | OPCODE_DCL_UAV_STRUCTURED
                if declared.register_type == OPERAND_TYPE_UNORDERED_ACCESS_VIEW =>
            {
                (&mut declarations.unordered_access, field(1))
            }
            _ => continue,
        };
        table.insert(logical, Origin { space });
    }
    declarations
}

fn relative_axis(operand: &Operand, axis: u32) -> bool {
    matches!((operand.header >> (22 + 3 * axis)) & 7, 2..=4)
}

fn resolve(
    operand: &Operand,
    class: BindingClass,
    five_one: bool,
    declarations: &Declarations,
) -> Resolved {
    let dimension = operand.index_dimension;
    match class {
        BindingClass::ConstantBuffer => {
            if five_one {
                if dimension < 2 || relative_axis(operand, 1) {
                    return Resolved::Unresolved;
                }
                let Some(logical) = operand.index.first().copied().flatten() else {
                    return Resolved::Unresolved;
                };
                let Some(origin) = declarations.constant_buffers.get(&logical) else {
                    return Resolved::Unresolved;
                };
                let Some(register) = operand.index.get(1).copied().flatten() else {
                    return Resolved::Unresolved;
                };
                Resolved::Binding {
                    class,
                    space: origin.space,
                    register,
                }
            } else {
                if dimension < 2 || relative_axis(operand, 0) {
                    return Resolved::Unresolved;
                }
                let Some(register) = operand.index.first().copied().flatten() else {
                    return Resolved::Unresolved;
                };
                Resolved::Binding {
                    class,
                    space: 0,
                    register,
                }
            }
        }
        BindingClass::ShaderResource | BindingClass::UnorderedAccess => {
            if five_one {
                if dimension < 2 || relative_axis(operand, 1) {
                    return Resolved::Unresolved;
                }
                let Some(logical) = operand.index.first().copied().flatten() else {
                    return Resolved::Unresolved;
                };
                let table = if class == BindingClass::ShaderResource {
                    &declarations.shader_resources
                } else {
                    &declarations.unordered_access
                };
                let Some(origin) = table.get(&logical) else {
                    return Resolved::Unresolved;
                };
                let Some(register) = operand.index.get(1).copied().flatten() else {
                    return Resolved::Unresolved;
                };
                Resolved::Binding {
                    class,
                    space: origin.space,
                    register,
                }
            } else {
                if dimension < 1 || relative_axis(operand, 0) {
                    return Resolved::Unresolved;
                }
                let Some(register) = operand.index.first().copied().flatten() else {
                    return Resolved::Unresolved;
                };
                Resolved::Binding {
                    class,
                    space: 0,
                    register,
                }
            }
        }
        _ => Resolved::NotBinding,
    }
}

pub(crate) fn analyze(code: &[u8]) -> Option<Analysis> {
    let container = Container::parse(code).ok()?;
    let data = container
        .chunks
        .iter()
        .find(|(id, _)| id == b"SHEX" || id == b"SHDR")?
        .1
        .clone();
    let (words, remainder) = data.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let tokens: Vec<u32> = words.iter().map(|word| u32::from_le_bytes(*word)).collect();
    if tokens.len() < 2 {
        return None;
    }
    let major = (tokens[0] >> 4) & 0xf;
    let minor = tokens[0] & 0xf;
    if major < 4 {
        return Some(Analysis {
            access: AccessSet::unknown(),
            sites: Vec::new(),
        });
    }
    let five_one = major > 5 || (major == 5 && minor >= 1);
    let instructions = parse_instructions(&tokens).ok()?;
    let declarations = if five_one {
        collect_declarations(&tokens, &instructions)
    } else {
        Declarations::default()
    };
    let mut reads = std::collections::BTreeSet::new();
    let mut writes = std::collections::BTreeSet::new();
    let mut sites = Vec::new();
    let mut complete = true;
    let mut atomics = false;
    for instruction in &instructions {
        if is_declaration(instruction.opcode) || instruction.opcode == OP_CUSTOMDATA {
            continue;
        }
        let name = mnemonic(instruction.opcode);
        let Ok(operands) = parse_instruction(
            &tokens,
            instruction.start,
            instruction.len,
            instruction.operand_start,
        ) else {
            complete = false;
            continue;
        };
        let write = is_write(name);
        for operand in &operands {
            let class = match operand.register_type {
                OPERAND_TYPE_CONSTANT_BUFFER => BindingClass::ConstantBuffer,
                OPERAND_TYPE_RESOURCE => BindingClass::ShaderResource,
                OPERAND_TYPE_UNORDERED_ACCESS_VIEW => BindingClass::UnorderedAccess,
                _ => continue,
            };
            match resolve(operand, class, five_one, &declarations) {
                Resolved::NotBinding => {}
                Resolved::Unresolved => complete = false,
                Resolved::Binding {
                    class,
                    space,
                    register,
                } => {
                    let access = if class == BindingClass::UnorderedAccess && write {
                        BindingAccess::from_bools(false, true)
                    } else {
                        BindingAccess::from_bools(true, false)
                    };
                    let binding = Binding::new(class, space, register);
                    if class == BindingClass::UnorderedAccess
                        && (name.starts_with("atomic_") || name.starts_with("imm_atomic_"))
                    {
                        atomics = true;
                    }
                    if class == BindingClass::UnorderedAccess && write {
                        writes.insert(binding);
                    } else {
                        reads.insert(binding);
                    }
                    sites.push(Site {
                        start: instruction.start,
                        binding,
                        access,
                    });
                }
            }
        }
    }
    Some(Analysis {
        access: AccessSet {
            reads,
            writes,
            read_ranges: std::collections::BTreeSet::new(),
            write_ranges: std::collections::BTreeSet::new(),
            write_layers: std::collections::BTreeMap::new(),
            heap_reads: std::collections::BTreeSet::new(),
            heap_writes: std::collections::BTreeSet::new(),
            elements: std::collections::BTreeMap::new(),
            complete,
            atomics,
            push_indexed: false,
        },
        sites,
    })
}

pub(crate) fn access(code: &[u8]) -> Option<AccessSet> {
    analyze(code).map(|analysis| analysis.access)
}
