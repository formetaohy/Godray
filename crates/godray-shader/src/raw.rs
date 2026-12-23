use std::collections::HashMap;

use rspirv::spirv::Op;

pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_EXT: u32 = 5454;
pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_TRAINING_EXT: u32 = 5455;
pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_NV: u32 = 5394;
pub(crate) const CAPABILITY_COOPERATIVE_VECTOR_TRAINING_NV: u32 = 5435;
pub(crate) const CAPABILITY_SHADER_CLOCK_KHR: u32 = 5055;
pub(crate) const CAPABILITY_UNTYPED_POINTERS_KHR: u32 = 4473;
pub(crate) const CAPABILITY_SHADER_EARLY_AND_LATE_FRAGMENT_TESTS_EXT: u32 = 5453;
pub(crate) const CAPABILITY_ABORT_KHR: u32 = 5120;
pub(crate) const CAPABILITY_CONSTANT_DATA_KHR: u32 = 5146;
pub(crate) const CAPABILITY_SPLIT_BARRIER_EXT: u32 = 6141;
pub(crate) const CAPABILITY_GROUP_NON_UNIFORM_PARTITIONED_EXT: u32 = 5297;
pub(crate) const CAPABILITY_RAY_TRACING_MULTI_LEVEL_ACCELERATION_STRUCTURE_AMDX: u32 = 5191;
pub(crate) const CAPABILITY_RAY_QUERY_MULTI_LEVEL_ACCELERATION_STRUCTURE_AMDX: u32 = 5192;
pub(crate) const CAPABILITY_TILE_IMAGE_COLOR_READ_ACCESS_EXT: u32 = 4166;
pub(crate) const CAPABILITY_TILE_IMAGE_DEPTH_READ_ACCESS_EXT: u32 = 4167;
pub(crate) const CAPABILITY_TILE_IMAGE_STENCIL_READ_ACCESS_EXT: u32 = 4168;
pub(crate) const CAPABILITY_SHADER_INVOCATION_REORDER_NV: u32 = 5383;
pub(crate) const CAPABILITY_SHADER_INVOCATION_REORDER_EXT: u32 = 5388;
pub(crate) const CAPABILITY_COOPERATIVE_MATRIX_CONVERSION_QCOM: u32 = 4496;
pub(crate) const CAPABILITY_MULTIPLE_WAIT_QUEUES_QCOM: u32 = 4539;
pub(crate) const CAPABILITY_IMAGE_GATHER_LINEAR_QCOM: u32 = 4543;
pub(crate) const CAPABILITY_IMAGE_GATHER_EXTENDED_MODES_QCOM: u32 = 4544;
pub(crate) const CAPABILITY_DOT_PRODUCT_FLOAT16_ACC_FLOAT32_VALVE: u32 = 6912;
pub(crate) const CAPABILITY_DOT_PRODUCT_FLOAT16_ACC_FLOAT16_VALVE: u32 = 6913;
pub(crate) const CAPABILITY_DOT_PRODUCT_BFLOAT16_ACC_VALVE: u32 = 6914;
pub(crate) const CAPABILITY_DOT_PRODUCT_FLOAT8_ACC_FLOAT32_VALVE: u32 = 6915;
pub(crate) const DECORATION_UTF_ENCODED_KHR: u32 = 5145;

const OP_TYPE_FLOAT: u16 = 22;
const OP_BITCAST_EXTRACT_EXT: u16 = 4195;
const OP_COOPERATIVE_MATRIX_GET_COORDINATE_EXT: u16 = 5363;
pub(crate) const OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV: u16 = 5367;
pub(crate) const OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV: u16 = 5368;
const OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT: u16 = 5387;
const OP_COOPERATIVE_VECTOR_MATRIX_LOAD_EXT: u16 = 5450;
const OP_COOPERATIVE_VECTOR_MATRIX_MUL_EXT: u16 = 5451;
const OP_COOPERATIVE_VECTOR_MATRIX_MUL_ADD_EXT: u16 = 5452;
const OP_COOPERATIVE_VECTOR_OUTER_PRODUCT_EXT: u16 = 5453;
const OP_COOPERATIVE_VECTOR_MATRIX_ACCUMULATE_EXT: u16 = 5454;
const OP_BIT_CAST_ARRAY_QCOM: u16 = 4497;
const OP_COMPOSITE_CONSTRUCT_COOP_MAT_QCOM: u16 = 4540;
const OP_COMPOSITE_EXTRACT_COOP_MAT_QCOM: u16 = 4541;
const OP_EXTRACT_SUB_ARRAY_QCOM: u16 = 4542;
const OP_IMAGE_GATHER_QCOM: u16 = 4545;
const OP_FDOT2_MIX_ACC32_VALVE: u16 = 6916;
const OP_FDOT2_MIX_ACC16_VALVE: u16 = 6917;
const OP_FDOT4_MIX_ACC32_VALVE: u16 = 6918;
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
        opcode: 43,
        name: Some("OpConstant"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: 50,
        name: Some("OpSpecConstant"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_TYPE_FLOAT,
        name: Some("OpTypeFloat"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_BITCAST_EXTRACT_EXT,
        name: Some("OpBitcastExtractEXT"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_MATRIX_GET_COORDINATE_EXT,
        name: Some("OpCooperativeMatrixGetCoordinateEXT"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV,
        name: Some("OpCooperativeMatrixLoadTensorNV"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV,
        name: Some("OpCooperativeMatrixStoreTensorNV"),
        shape: RawShape::Managed,
        write_pointer_word: None,
    },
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
    RawOpcode {
        opcode: OP_BIT_CAST_ARRAY_QCOM,
        name: Some("OpBitCastArrayQCOM"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COMPOSITE_CONSTRUCT_COOP_MAT_QCOM,
        name: Some("OpCompositeConstructCoopMatQCOM"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_COMPOSITE_EXTRACT_COOP_MAT_QCOM,
        name: Some("OpCompositeExtractCoopMatQCOM"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_EXTRACT_SUB_ARRAY_QCOM,
        name: Some("OpExtractSubArrayQCOM"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_IMAGE_GATHER_QCOM,
        name: Some("OpImageGatherQCOM"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_FDOT2_MIX_ACC32_VALVE,
        name: Some("OpFDot2MixAcc32VALVE"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_FDOT2_MIX_ACC16_VALVE,
        name: Some("OpFDot2MixAcc16VALVE"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
    RawOpcode {
        opcode: OP_FDOT4_MIX_ACC32_VALVE,
        name: Some("OpFDot4MixAcc32VALVE"),
        shape: RawShape::Result,
        write_pointer_word: None,
    },
];

const RAW_OPCODE_LIST: &[u16] = &[
    4505, 4537, 4538, 4545, 5158, 5159, 5193, 5194, 5195, 5196, 5197, 5198, 5199, 5200, 5201, 5296,
    6208, 6217, 6219, 6258, 6259, 6267, 6424,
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

pub(crate) fn translate_encoded_float_constant(
    opcode: u16,
    instruction: &[u32],
    encoded_types: &HashMap<u32, u32>,
    synthetic_type: u32,
) -> Option<Translation> {
    if synthetic_type == 0 || !matches!(opcode, 43 | 50) || instruction.len() < 4 {
        return None;
    }
    let result_type = instruction[1];
    if !encoded_types.contains_key(&result_type) {
        return None;
    }
    let recorded = RawInstruction {
        opcode,
        words: instruction.to_vec(),
    };
    let mut words = vec![
        code_in(instruction.len(), opcode as u32),
        synthetic_type,
        instruction[2],
    ];
    words.extend_from_slice(&instruction[3..]);
    Some(Translation {
        words,
        anchor: instruction[2],
        result: None,
        instruction: recorded,
    })
}

pub(crate) fn translate_known_overlay(
    opcode: u16,
    instruction: &[u32],
    bound: &mut u32,
    placeholder_type: u32,
) -> Option<Result<Translation, ()>> {
    let recorded = RawInstruction {
        opcode,
        words: instruction.to_vec(),
    };
    match opcode {
        OP_TYPE_FLOAT => {
            if instruction.len() != 4 {
                return None;
            }
            if matches!(instruction[3], 0 | 4214 | 4215) {
                return None;
            }
            let result = instruction[1];
            let words = vec![code_in(3, Op::TypeFloat as u32), result, instruction[2]];
            Some(Ok(Translation {
                words,
                anchor: result,
                result: None,
                instruction: recorded,
            }))
        }
        OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV => {
            if instruction.len() < 8 {
                return Some(Err(()));
            }
            let result = instruction[2];
            let words = vec![code_in(3, Op::Undef as u32), instruction[1], result];
            Some(Ok(Translation {
                words,
                anchor: result,
                result: None,
                instruction: recorded,
            }))
        }
        OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV => {
            if instruction.len() < 6 || placeholder_type == 0 {
                return Some(Err(()));
            }
            let marker = *bound;
            *bound = bound.saturating_add(1);
            let words = vec![code_in(3, Op::Undef as u32), placeholder_type, marker];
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
        OP_BITCAST_EXTRACT_EXT | OP_COOPERATIVE_MATRIX_GET_COORDINATE_EXT => {
            if instruction.len() != 5 {
                return Some(Err(()));
            }
            let result = instruction[2];
            let words = vec![code_in(3, Op::Undef as u32), instruction[1], result];
            Some(Ok(Translation {
                words,
                anchor: result,
                result: None,
                instruction: recorded,
            }))
        }
        OP_TYPE_COOPERATIVE_VECTOR_MATRIX_EXT => {
            if instruction.len() != 6 {
                return Some(Err(()));
            }
            let result = instruction[1];
            let string = string_words("GodrayUnknownType");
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

fn format_id_list(words: &[u32]) -> String {
    words
        .iter()
        .map(|word| format!("%{word}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn tensor_operand_names(mask: u32) -> String {
    let mut names = Vec::new();
    if mask & 0x1 != 0 {
        names.push("TensorView".to_owned());
    }
    if mask & 0x2 != 0 {
        names.push("DecodeFunc".to_owned());
    }
    if mask & 0x4 != 0 {
        names.push("DecodeVectorFunc".to_owned());
    }
    if names.is_empty() {
        "None".to_owned()
    } else {
        names.join("|")
    }
}

fn memory_access_extra(mask: u32) -> usize {
    let mut extra = 0;
    if mask & 0x2 != 0 {
        extra += 1;
    }
    if mask & 0x8 != 0 {
        extra += 1;
    }
    if mask & 0x10 != 0 {
        extra += 1;
    }
    if mask & 0x10000 != 0 {
        extra += 1;
    }
    if mask & 0x20000 != 0 {
        extra += 1;
    }
    extra
}

pub(crate) fn text(instruction: &RawInstruction) -> String {
    let Some(name) = opcode_name(instruction.opcode) else {
        return String::new();
    };
    let words = &instruction.words;
    let operands = |slice: &[u32]| format_id_list(slice);
    match instruction.opcode {
        43 | 50 => {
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
        OP_TYPE_FLOAT => {
            if words.len() < 3 {
                return name.to_owned();
            }
            let encoding = words
                .get(3)
                .and_then(|value| crate::interface::FloatEncoding::from_spirv(*value))
                .map(|encoding| format!(" {}", encoding.spec_name()))
                .unwrap_or_default();
            format!("%{} = {name} {}{encoding}", words[1], words[2])
        }
        OP_BITCAST_EXTRACT_EXT | OP_COOPERATIVE_MATRIX_GET_COORDINATE_EXT => {
            if words.len() < 3 {
                return name.to_owned();
            }
            let rest = operands(&words[3..]);
            if rest.is_empty() {
                format!("%{} = {name} %{}", words[2], words[1])
            } else {
                format!("%{} = {name} %{} {rest}", words[2], words[1])
            }
        }
        OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV => {
            if words.len() < 8 {
                return name.to_owned();
            }
            let memory_mask = words[6];
            let tensor_index = 7 + memory_access_extra(memory_mask);
            let memory_extra = operands(words.get(7..tensor_index).unwrap_or(&[]));
            let memory_suffix = if memory_extra.is_empty() {
                String::new()
            } else {
                format!(" ({memory_extra})")
            };
            let tensor_mask = words.get(tensor_index).copied().unwrap_or(0);
            let extra = operands(words.get(tensor_index + 1..).unwrap_or(&[]));
            let tensor_names = tensor_operand_names(tensor_mask);
            let suffix = if extra.is_empty() {
                String::new()
            } else {
                format!(" {extra}")
            };
            format!(
                "%{} = {name} %{} %{} %{} %{} 0x{:x}{memory_suffix} {tensor_names} ({tensor_mask:#x}){suffix}",
                words[2], words[1], words[3], words[4], words[5], memory_mask
            )
        }
        OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV => {
            if words.len() < 6 {
                return name.to_owned();
            }
            let memory_mask = words[4];
            let tensor_index = 5 + memory_access_extra(memory_mask);
            let memory_extra = operands(words.get(5..tensor_index).unwrap_or(&[]));
            let memory_suffix = if memory_extra.is_empty() {
                String::new()
            } else {
                format!(" ({memory_extra})")
            };
            let tensor_mask = words.get(tensor_index).copied().unwrap_or(0);
            let extra = operands(words.get(tensor_index + 1..).unwrap_or(&[]));
            let tensor_names = tensor_operand_names(tensor_mask);
            let suffix = if extra.is_empty() {
                String::new()
            } else {
                format!(" {extra}")
            };
            format!(
                "{name} %{} %{} %{} 0x{:x}{memory_suffix} {tensor_names} ({tensor_mask:#x}){suffix}",
                words[1], words[2], words[3], memory_mask
            )
        }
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
            if shape(instruction.opcode) == Some(RawShape::Result) && words.len() >= 3 {
                let rest = operands(&words[3..]);
                let prefix = format!("%{} = {name} %{}", words[2], words[1]);
                if rest.is_empty() {
                    prefix
                } else {
                    format!("{prefix} {rest}")
                }
            } else {
                let rest = operands(&words[1..]);
                if rest.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name} {rest}")
                }
            }
        }
    }
}

pub(crate) fn capability_feature(
    value: u32,
    maintenance1: bool,
    nv2: bool,
) -> Option<&'static str> {
    Some(match value {
        CAPABILITY_ABORT_KHR => "AbortKHR",
        CAPABILITY_CONSTANT_DATA_KHR => "ConstantDataKHR",
        CAPABILITY_SPLIT_BARRIER_EXT => "SplitBarrierEXT",
        CAPABILITY_SHADER_CLOCK_KHR => "ShaderClockKHR",
        CAPABILITY_UNTYPED_POINTERS_KHR => "UntypedPointersKHR",
        CAPABILITY_SHADER_EARLY_AND_LATE_FRAGMENT_TESTS_EXT => "ShaderEarlyAndLateFragmentTestsEXT",
        CAPABILITY_COOPERATIVE_VECTOR_EXT => "CooperativeVectorEXT",
        CAPABILITY_COOPERATIVE_VECTOR_TRAINING_EXT => "CooperativeVectorTrainingEXT",
        CAPABILITY_COOPERATIVE_VECTOR_NV => "CooperativeVectorNV",
        CAPABILITY_COOPERATIVE_VECTOR_TRAINING_NV => "CooperativeVectorTrainingNV",
        CAPABILITY_RAY_TRACING_MULTI_LEVEL_ACCELERATION_STRUCTURE_AMDX => {
            "RayTracingMultiLevelAccelerationStructureAMDX"
        }
        CAPABILITY_RAY_QUERY_MULTI_LEVEL_ACCELERATION_STRUCTURE_AMDX => {
            "RayQueryMultiLevelAccelerationStructureAMDX"
        }
        CAPABILITY_TILE_IMAGE_COLOR_READ_ACCESS_EXT => "TileImageColorReadAccessEXT",
        CAPABILITY_TILE_IMAGE_DEPTH_READ_ACCESS_EXT => "TileImageDepthReadAccessEXT",
        CAPABILITY_TILE_IMAGE_STENCIL_READ_ACCESS_EXT => "TileImageStencilReadAccessEXT",
        CAPABILITY_SHADER_INVOCATION_REORDER_NV => "ShaderInvocationReorderNV",
        CAPABILITY_SHADER_INVOCATION_REORDER_EXT => "ShaderInvocationReorderEXT",
        CAPABILITY_COOPERATIVE_MATRIX_CONVERSION_QCOM => "CooperativeMatrixConversionQCOM",
        CAPABILITY_MULTIPLE_WAIT_QUEUES_QCOM => "MultipleWaitQueuesQCOM",
        CAPABILITY_IMAGE_GATHER_LINEAR_QCOM => "ImageGatherLinearQCOM",
        CAPABILITY_IMAGE_GATHER_EXTENDED_MODES_QCOM => "ImageGatherExtendedModesQCOM",
        CAPABILITY_DOT_PRODUCT_FLOAT16_ACC_FLOAT32_VALVE => "DotProductFloat16AccFloat32VALVE",
        CAPABILITY_DOT_PRODUCT_FLOAT16_ACC_FLOAT16_VALVE => "DotProductFloat16AccFloat16VALVE",
        CAPABILITY_DOT_PRODUCT_BFLOAT16_ACC_VALVE => "DotProductBFloat16AccVALVE",
        CAPABILITY_DOT_PRODUCT_FLOAT8_ACC_FLOAT32_VALVE => "DotProductFloat8AccFloat32VALVE",
        4174 => "TensorsARM",
        4175 => "StorageTensorArrayDynamicIndexingARM",
        4176 => "StorageTensorArrayNonUniformIndexingARM",
        4201 => "CooperativeMatrixLayoutsARM",
        4212 => "Float8EXT",
        4213 => "Float8CooperativeMatrixEXT",
        4228 => "Float6EXT",
        4229 => "Float4EXT",
        4230 => "Float8UnsignedE8M0EXT",
        4231 => "MXInt8EXT",
        4232 => "BitcastExtractEXT",
        4428 => "WorkgroupMemoryExplicitLayoutKHR",
        4429 => "WorkgroupMemoryExplicitLayout8BitAccessKHR",
        4430 => "WorkgroupMemoryExplicitLayout16BitAccessKHR",
        4484 => "TextureSampleWeightedQCOM",
        4485 => "TextureBoxFilterQCOM",
        4486 => "TextureBlockMatchQCOM",
        4498 => "TextureBlockMatch2QCOM",
        5087 => "QuadControlKHR",
        5116 => "BFloat16TypeKHR",
        5117 => "BFloat16DotProductKHR",
        5118 => "BFloat16CooperativeMatrixKHR",
        5284 => "FragmentBarycentricKHR",
        5336 => "RayTracingPositionFetchKHR",
        5380 => "DisplacementMicromapNV",
        5381 => "RayTracingOpacityMicromapKHR",
        5391 => "RayQueryPositionFetchKHR",
        5404 => "AtomicFloat16VectorNV",
        5409 => "RayTracingDisplacementMicromapNV",
        5414 => "RawAccessChainsNV",
        5418 => "RayTracingSpheresGeometryNV",
        5419 => "RayTracingLinearSweptSpheresGeometryNV",
        5423 => "PushConstantBanksNV",
        5425 => "LongVectorEXT",
        5426 => "Shader64BitIndexingEXT",
        5437 => "RayTracingClusterAccelerationStructureNV",
        5429 => "CooperativeMatrixConversionsEXT",
        5430 if maintenance1 || !nv2 => "CooperativeMatrixReductionsEXT",
        5430 => "CooperativeMatrixReductionsNV",
        5431 => "CooperativeMatrixConversionsNV",
        5432 if maintenance1 || !nv2 => "CooperativeMatrixPerElementOperationsEXT",
        5432 => "CooperativeMatrixPerElementOperationsNV",
        5433 => "CooperativeMatrixTensorAddressingNV",
        5434 => "CooperativeMatrixBlockLoadsNV",
        5438 => "CooperativeMatrixGetCoordinateEXT",
        5439 => "TensorAddressingNV",
        5447 => "CooperativeMatrixDecodeVectorNV",
        5629 => "ExpectAssumeKHR",
        6022 => "CooperativeMatrixKHR",
        6024 => "ReplicatedCompositesEXT",
        6026 => "GroupNonUniformRotateKHR",
        6030 => "FMAKHR",
        6032 => "RayTracingOpacityMicromapExecutionModeKHR",
        6226 => "BFloat16ArithmeticEXT",
        _ => return None,
    })
}

pub(crate) fn decoration_name(value: u32) -> Option<&'static str> {
    match value {
        DECORATION_UTF_ENCODED_KHR => Some("UTFEncodedKHR"),
        4216 => Some("SaturatedToLargestFloat8NormalConversionEXT"),
        5440 => Some("CooperativeMatrixTransposeEXT"),
        _ => None,
    }
}

pub(crate) fn opcode_feature(opcode: u16) -> Option<&'static str> {
    match opcode {
        OP_ABORT_KHR => Some("AbortKHR"),
        OP_CONSTANT_DATA_KHR | OP_SPEC_CONSTANT_DATA_KHR => Some("ConstantDataKHR"),
        OP_BITCAST_EXTRACT_EXT => Some("BitcastExtractEXT"),
        OP_COOPERATIVE_MATRIX_GET_COORDINATE_EXT => Some("CooperativeMatrixGetCoordinateEXT"),
        OP_BIT_CAST_ARRAY_QCOM
        | OP_COMPOSITE_CONSTRUCT_COOP_MAT_QCOM
        | OP_COMPOSITE_EXTRACT_COOP_MAT_QCOM
        | OP_EXTRACT_SUB_ARRAY_QCOM => Some("CooperativeMatrixConversionQCOM"),
        OP_IMAGE_GATHER_QCOM => Some("ImageGatherLinearQCOM"),
        _ => None,
    }
}
