use std::collections::HashMap;

use rspirv::spirv::Op;

pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_EXT: u32 = 5454;
pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_TRAINING_EXT: u32 = 5455;
pub(crate) const CAPABILITY_ABORT_KHR: u32 = 5120;
pub(crate) const CAPABILITY_CONSTANT_DATA_KHR: u32 = 5146;
pub(crate) const CAPABILITY_SPLIT_BARRIER_EXT: u32 = 6141;
pub(crate) const DECORATION_UTF_ENCODED_KHR: u32 = 5145;

const OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT: u16 = 5387;
const OP_COOPERATIVE_VECTOR_MATRIX_LOAD_EXT: u16 = 5450;
const OP_COOPERATIVE_VECTOR_MATRIX_MUL_EXT: u16 = 5451;
const OP_COOPERATIVE_VECTOR_MATRIX_MUL_ADD_EXT: u16 = 5452;
const OP_COOPERATIVE_VECTOR_OUTER_PRODUCT_EXT: u16 = 5453;
const OP_COOPERATIVE_VECTOR_MATRIX_ACCUMULATE_EXT: u16 = 5454;
pub(crate) const OP_ABORT_KHR: u16 = 5121;
pub(crate) const OP_CONSTANT_DATA_KHR: u16 = 5147;
pub(crate) const OP_SPEC_CONSTANT_DATA_KHR: u16 = 5148;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RawShape {
    Managed,
    Result,
    Unit,
}

#[derive(Clone, Copy)]
pub(crate) struct RawOpcode {
    pub opcode: u16,
    pub name: Option<&'static str>,
    pub shape: RawShape,
    pub write_pointer_word: Option<usize>,
}

const RAW_OPCODES: &[RawOpcode] = &[
    RawOpcode {
        opcode: OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT,
        name: Some("OpTypeCooperativeVectorMatrixEXT"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_VECTOR_MATRIX_LOAD_EXT,
        name: Some("OpCooperativeVectorMatrixLoadEXT"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_VECTOR_MATRIX_MUL_EXT,
        name: Some("OpCooperativeVectorMatrixMulEXT"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_VECTOR_MATRIX_MUL_ADD_EXT,
        name: Some("OpCooperativeVectorMatrixMulAddEXT"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_VECTOR_OUTER_PRODUCT_EXT,
        name: Some("OpCooperativeVectorOuterProductEXT"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_VECTOR_MATRIX_ACCUMULATE_EXT,
        name: Some("OpCooperativeVectorMatrixAccumulateEXT"),
        shape: RawShape::Managed,
        write_pointer_word: Some(1),
    },
    RawOpcode {
        opcode: OP_ABORT_KHR,
        name: Some("OpAbortKHR"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_CONSTANT_DATA_KHR,
        name: Some("OpConstantDataKHR"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_SPEC_CONSTANT_DATA_KHR,
        name: Some("OpSpecConstantDataKHR"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
];

const RAW_OPCODE_LIST: &[u16] = &[
    4195, 4505, 4537, 4538, 4545, 5158, 5159, 5193, 5194, 5195, 5196, 5197, 5198, 5199, 5200, 5201,
    5363, 6208, 6217, 6219, 6258, 6259, 6267, 6424, 6916, 6917, 6918,
];

pub(crate) fn spec(opcode: u16) -> Option<RawOpcode> {
    if let Some(entry) = RAW_OPCODES.iter().find(|entry| entry.opcode == opcode) {
        return Some(*entry);
    }
    RAW_OPCODE_LIST.contains(&opcode).then_some(RawOpcode {
        opcode,
        name: None,
        shape: match opcode {
            4538 | 6259 | 6267 => RawShape::Unit,
            _ => RawShape::Result,
        },
        write_pointer_word: None,
    })
}

pub(crate) fn shape(opcode: u16) -> Option<RawShape> {
    spec(opcode).map(|entry| entry.shape)
}

pub(crate) fn write_pointer_word(opcode: u16) -> Option<usize> {
    RAW_OPCODES
        .iter()
        .find(|entry| entry.opcode == opcode)
        .and_then(|entry| entry.write_pointer_word)
}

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
    spec(opcode).and_then(|entry| entry.name)
}

pub(crate) fn is_managed(opcode: u16) -> bool {
    shape(opcode) == Some(RawShape::Managed)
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
        OP_ABORT_KHR => {
            if instruction.len() != 3 {
                return Some(Err(()));
            }
            let marker = *bound;
            *bound = bound.saturating_add(1);
            let words = vec![code_in(2, Op::ReturnValue as u32), marker];
            Some(Ok(Translation {
                words,
                anchor: marker,
                result: None,
                instruction: recorded,
            }))
        }
        OP_CONSTANT_DATA_KHR | OP_SPEC_CONSTANT_DATA_KHR => {
            if instruction.len() < 3 {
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
        OP_ABORT_KHR => {
            let rest = operands(&words[1..]);
            if rest.is_empty() {
                name.to_owned()
            } else {
                format!("{name} {rest}")
            }
        }
        OP_CONSTANT_DATA_KHR | OP_SPEC_CONSTANT_DATA_KHR => {
            if words.len() < 3 {
                return name.to_owned();
            }
            let literals = words[3..]
                .iter()
                .map(|word| format!("{word:#010x}"))
                .collect::<Vec<_>>()
                .join(" ");
            let prefix = format!("%{} = {name} %{}", words[2], words[1]);
            if literals.is_empty() {
                prefix
            } else {
                format!("{prefix} {literals}")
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

pub(crate) fn capability_name(value: u32) -> Option<&'static str> {
    match value {
        CAPABILITY_ABORT_KHR => Some("AbortKHR"),
        CAPABILITY_CONSTANT_DATA_KHR => Some("ConstantDataKHR"),
        CAPABILITY_SPLIT_BARRIER_EXT => Some("SplitBarrierEXT"),
        _ => None,
    }
}

pub(crate) fn decoration_name(value: u32) -> Option<&'static str> {
    match value {
        DECORATION_UTF_ENCODED_KHR => Some("UTFEncodedKHR"),
        _ => None,
    }
}

pub(crate) fn opcode_feature(opcode: u16) -> Option<&'static str> {
    match opcode {
        OP_ABORT_KHR => Some("AbortKHR"),
        OP_CONSTANT_DATA_KHR | OP_SPEC_CONSTANT_DATA_KHR => Some("ConstantDataKHR"),
        _ => None,
    }
}
