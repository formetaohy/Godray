use std::collections::HashMap;

use rspirv::spirv::Op;

pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_EXT: u32 = 5454;
pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_TRAINING_EXT: u32 = 5455;

const OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT: u16 = 5387;
const OP_COOPERATIVE_VECTOR_MATRIX_LOAD_EXT: u16 = 5450;
const OP_COOPERATIVE_VECTOR_MATRIX_MUL_EXT: u16 = 5451;
const OP_COOPERATIVE_VECTOR_MATRIX_MUL_ADD_EXT: u16 = 5452;
const OP_COOPERATIVE_VECTOR_OUTER_PRODUCT_EXT: u16 = 5453;
const OP_COOPERATIVE_VECTOR_MATRIX_ACCUMULATE_EXT: u16 = 5454;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RawType {
    CooperativeVectorMatrix {
        component: u32,
        rows: u32,
        columns: u32,
        usage: u32,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct RawInstruction {
    pub opcode: u16,
    pub words: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RawIndex {
    pub types: HashMap<u32, RawType>,
    pub instructions: HashMap<u32, RawInstruction>,
    pub long_vector: bool,
}

impl RawIndex {
    pub(crate) fn instruction(&self, anchor: u32) -> Option<&RawInstruction> {
        self.instructions.get(&anchor)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.instructions.is_empty()
    }

    pub(crate) fn mark_capability(&mut self, capability: u32) {
        if matches!(
            capability,
            CAPABILITY_COOPERATIVE_VECTOR_EXT | CAPABILITY_COOPERATIVE_VECTOR_TRAINING_EXT
        ) {
            self.long_vector = true;
        }
    }
}

pub(crate) fn opcode_name(opcode: u16) -> Option<&'static str> {
    Some(match opcode {
        OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT => "OpTypeCooperativeVectorMatrixEXT",
        OP_COOPERATIVE_VECTOR_MATRIX_LOAD_EXT => "OpCooperativeVectorMatrixLoadEXT",
        OP_COOPERATIVE_VECTOR_MATRIX_MUL_EXT => "OpCooperativeVectorMatrixMulEXT",
        OP_COOPERATIVE_VECTOR_MATRIX_MUL_ADD_EXT => "OpCooperativeVectorMatrixMulAddEXT",
        OP_COOPERATIVE_VECTOR_OUTER_PRODUCT_EXT => "OpCooperativeVectorOuterProductEXT",
        OP_COOPERATIVE_VECTOR_MATRIX_ACCUMULATE_EXT => "OpCooperativeVectorMatrixAccumulateEXT",
        _ => return None,
    })
}

pub(crate) fn is_managed(opcode: u16) -> bool {
    opcode_name(opcode).is_some()
}

fn code_in(total: usize, opcode: u32) -> u32 {
    ((total as u32) << 16) | opcode
}

fn string_words(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

pub(crate) struct Translation {
    pub words: Vec<u32>,
    pub anchor: u32,
    pub result: Option<(u32, RawType)>,
    pub instruction: RawInstruction,
}

pub(crate) fn translate(
    opcode: u16,
    instruction: &[u32],
    bound: &mut u32,
) -> Option<Result<Translation, ()>> {
    if !is_managed(opcode) {
        return None;
    }
    let recorded = RawInstruction {
        opcode,
        words: instruction.to_vec(),
    };
    match opcode {
        OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT => {
            if instruction.len() != 6 {
                return Some(Err(()));
            }
            let result = instruction[1];
            let string = string_words("LampasUnknownType");
            let total = 2 + string.len();
            let mut words = Vec::with_capacity(total);
            words.push(code_in(total, Op::TypeOpaque as u32));
            words.push(result);
            words.extend_from_slice(&string);
            let ty = RawType::CooperativeVectorMatrix {
                component: instruction[2],
                rows: instruction[3],
                columns: instruction[4],
                usage: instruction[5],
            };
            Some(Ok(Translation {
                words,
                anchor: result,
                result: Some((result, ty)),
                instruction: recorded,
            }))
        }
        OP_COOPERATIVE_VECTOR_MATRIX_LOAD_EXT => {
            if instruction.len() != 7 {
                return Some(Err(()));
            }
            let words = vec![
                code_in(5, Op::CooperativeMatrixLoadKHR as u32),
                instruction[1],
                instruction[2],
                instruction[3],
                instruction[4],
            ];
            Some(Ok(Translation {
                words,
                anchor: instruction[2],
                result: None,
                instruction: recorded,
            }))
        }
        OP_COOPERATIVE_VECTOR_MATRIX_MUL_EXT => {
            if instruction.len() < 6 {
                return Some(Err(()));
            }
            let words = vec![code_in(3, Op::Undef as u32), instruction[1], instruction[2]];
            Some(Ok(Translation {
                words,
                anchor: instruction[2],
                result: None,
                instruction: recorded,
            }))
        }
        OP_COOPERATIVE_VECTOR_MATRIX_MUL_ADD_EXT => {
            if instruction.len() < 7 {
                return Some(Err(()));
            }
            let words = vec![code_in(3, Op::Undef as u32), instruction[1], instruction[2]];
            Some(Ok(Translation {
                words,
                anchor: instruction[2],
                result: None,
                instruction: recorded,
            }))
        }
        OP_COOPERATIVE_VECTOR_OUTER_PRODUCT_EXT => {
            if instruction.len() != 5 {
                return Some(Err(()));
            }
            let words = vec![code_in(3, Op::Undef as u32), instruction[1], instruction[2]];
            Some(Ok(Translation {
                words,
                anchor: instruction[2],
                result: None,
                instruction: recorded,
            }))
        }
        OP_COOPERATIVE_VECTOR_MATRIX_ACCUMULATE_EXT => {
            if instruction.len() < 4 {
                return Some(Err(()));
            }
            let marker = *bound;
            *bound = bound.saturating_add(1);
            let words = vec![
                code_in(7, Op::CooperativeVectorOuterProductAccumulateNV as u32),
                instruction[1],
                instruction[2],
                instruction[3],
                marker,
                marker,
                marker,
            ];
            Some(Ok(Translation {
                words,
                anchor: marker,
                result: None,
                instruction: recorded,
            }))
        }
        _ => None,
    }
}

pub(crate) fn text(instruction: &RawInstruction) -> String {
    let Some(name) = opcode_name(instruction.opcode) else {
        return String::new();
    };
    let words = &instruction.words;
    let operands = |slice: &[u32]| {
        slice
            .iter()
            .map(|word| format!("%{word}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    match instruction.opcode {
        OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT => {
            if words.len() < 2 {
                return name.to_owned();
            }
            let rest = operands(&words[2..]);
            if rest.is_empty() {
                format!("%{} = {name}", words[1])
            } else {
                format!("%{} = {name} {rest}", words[1])
            }
        }
        OP_COOPERATIVE_VECTOR_MATRIX_MUL_EXT
        | OP_COOPERATIVE_VECTOR_MATRIX_MUL_ADD_EXT
        | OP_COOPERATIVE_VECTOR_OUTER_PRODUCT_EXT
        | OP_COOPERATIVE_VECTOR_MATRIX_LOAD_EXT => {
            if words.len() < 3 {
                return name.to_owned();
            }
            let rest = operands(&words[3..]);
            if rest.is_empty() {
                format!("%{} = {name}  %{}", words[2], words[1])
            } else {
                format!("%{} = {name}  %{} {rest}", words[2], words[1])
            }
        }
        _ => {
            let rest = operands(&words[1..]);
            if rest.is_empty() {
                name.to_owned()
            } else {
                format!("{name} {rest}")
            }
        }
    }
}
