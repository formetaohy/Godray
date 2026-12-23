use std::collections::{HashMap, HashSet};

use rspirv::spirv::Op;

use crate::error::{Error, Result};

const CAPABILITY_ABORT_KHR: u32 = 5120;
const CAPABILITY_CONSTANT_DATA_KHR: u32 = 5146;
const CAPABILITY_SPLIT_BARRIER_EXT: u32 = 6141;
const DECORATION_SPEC_ID: u32 = 1;
const DECORATION_UTF_ENCODED_KHR: u32 = 5145;
const OP_ABORT_KHR: u16 = 5121;
const OP_CONSTANT_DATA_KHR: u16 = 5147;
const OP_SPEC_CONSTANT_DATA_KHR: u16 = 5148;
const OP_CONTROL_BARRIER_ARRIVE_EXT: u16 = 6142;
const OP_CONTROL_BARRIER_WAIT_EXT: u16 = 6143;
const CAPABILITY_REPLICATED_COMPOSITES_EXT: u32 = 6024;
const CAPABILITY_FMA_KHR: u32 = 6030;
const OP_CONSTANT_COMPOSITE_REPLICATE_EXT: u16 = 4461;
const OP_SPEC_CONSTANT_COMPOSITE_REPLICATE_EXT: u16 = 4462;
const OP_COMPOSITE_CONSTRUCT_REPLICATE_EXT: u16 = 4463;
const OP_FMA_KHR: u16 = 4427;
const CAPABILITY_SHADER_EARLY_AND_LATE_FRAGMENT_TESTS_EXT: u32 = 5453;
const CAPABILITY_EXPECT_ASSUME_KHR: u32 = 5629;
const OP_ASSUME_TRUE_KHR: u16 = 5630;
const OP_EXPECT_KHR: u16 = 5631;
const EXECUTION_MODE_EARLY_AND_LATE_FRAGMENT_TESTS_EXT: u32 = 5452;
const EXECUTION_MODE_EARLY_AND_LATE_FRAGMENT_TESTS_AMD: u32 = 5451;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Supports {
    pub split_barrier: bool,
    pub shader_abort: bool,
    pub constant_data: bool,
    pub replicated_composites: bool,
    pub shader_fma: bool,
    pub early_late_fragment_tests_ext: bool,
    pub early_late_fragment_tests_amd: bool,
    pub expect_assume: bool,
}

struct RawInstruction {
    opcode: u16,
    words: Vec<u32>,
}

fn header(opcode: u32, operands: &[u32]) -> u32 {
    (((operands.len() + 1) as u32) << 16) | opcode
}

fn make_instruction(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = Vec::with_capacity(operands.len() + 1);
    words.push(header(opcode, operands));
    words.extend_from_slice(operands);
    words
}

fn parse(words: &[u32]) -> Result<Vec<RawInstruction>> {
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return Err(Error::Lowering(
            "shader lowering expects a SPIR-V module".to_owned(),
        ));
    }
    let mut instructions = Vec::new();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let code = words[cursor];
        let length = (code >> 16) as usize;
        let opcode = (code & 0xffff) as u16;
        if length == 0 || cursor + length > words.len() {
            return Err(Error::Lowering(
                "shader lowering found a truncated instruction".to_owned(),
            ));
        }
        instructions.push(RawInstruction {
            opcode,
            words: words[cursor..cursor + length].to_vec(),
        });
        cursor += length;
    }
    Ok(instructions)
}

fn string_operand(words: &[u32]) -> String {
    let mut bytes = Vec::new();
    'words: for word in words.iter().skip(1) {
        for byte in word.to_le_bytes() {
            if byte == 0 {
                break 'words;
            }
            bytes.push(byte);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn is_opcode(opcode: u16, target: Op) -> bool {
    u32::from(opcode) == target as u32
}

fn extension_matches(words: &[u32], names: &[&str]) -> bool {
    let name = string_operand(words);
    names.iter().any(|candidate| *candidate == name)
}

fn capability(words: &[u32]) -> Option<u32> {
    words.get(1).copied()
}

fn decoration_operand(words: &[u32]) -> Option<(Option<u32>, usize, u32)> {
    let op = u32::from((words[0] & 0xffff) as u16);
    if op == Op::Decorate as u32 || op == Op::DecorateId as u32 || op == Op::DecorateString as u32 {
        return Some((words.get(1).copied(), 2, words.get(2).copied().unwrap_or(0)));
    }
    if op == Op::MemberDecorate as u32 || op == Op::MemberDecorateString as u32 {
        return Some((words.get(1).copied(), 3, words.get(3).copied().unwrap_or(0)));
    }
    None
}

#[derive(Clone, Copy)]
struct IntegerType {
    width: u32,
}

fn parse_constant(words: &[u32]) -> Option<(u32, u32, Vec<u32>)> {
    if words.len() < 4 {
        return None;
    }
    Some((
        words[1],
        words[2],
        words.get(3..).map_or_else(Vec::new, <[u32]>::to_vec),
    ))
}

fn constant_value(literals: &[u32], width: u32) -> Option<u64> {
    match width {
        64 => {
            let low = *literals.first()?;
            let high = *literals.get(1)?;
            Some(u64::from(low) | (u64::from(high) << 32))
        }
        32 => literals.first().map(|value| u64::from(*value)),
        16 => literals.first().map(|value| u64::from(*value & 0xffff)),
        8 => literals.first().map(|value| u64::from(*value & 0xff)),
        _ => None,
    }
}

fn element_values(data: &[u32], width: u32, count: usize) -> Result<Vec<u64>> {
    let bits = (width as usize)
        .checked_mul(count)
        .ok_or_else(|| Error::Lowering("constant data size overflows".to_owned()))?;
    let needed = bits.div_ceil(32);
    if data.len() < needed {
        return Err(Error::Lowering(format!(
            "constant data carries {} words but {needed} are needed for {count} elements of {width} bits",
            data.len()
        )));
    }
    let mut values = Vec::with_capacity(count);
    for index in 0..count {
        let value = match width {
            8 => {
                let bit = index * 8;
                u64::from((data[bit / 32] >> (bit % 32)) & 0xff)
            }
            16 => {
                let bit = index * 16;
                u64::from((data[bit / 32] >> (bit % 32)) & 0xffff)
            }
            32 => u64::from(data[index]),
            64 => {
                let index = index * 2;
                u64::from(data[index]) | (u64::from(data[index + 1]) << 32)
            }
            _ => unreachable!("validated integer width"),
        };
        values.push(value);
    }
    Ok(values)
}

fn constant_words(width: u32, value: u64) -> Vec<u32> {
    if width == 64 {
        vec![value as u32, (value >> 32) as u32]
    } else {
        vec![value as u32]
    }
}

pub fn lower(words: &[u32], supports: Supports) -> Result<Option<Vec<u32>>> {
    let instructions = parse(words)?;
    let mut lower_split = false;
    let mut lower_abort = false;
    let mut lower_constant = false;
    let mut lower_replicated = false;
    let mut lower_fma = false;
    let mut lower_early_late_ext = false;
    let mut lower_early_late_amd = false;
    let mut lower_expect_assume = false;
    for instruction in &instructions {
        match instruction.opcode {
            opcode if is_opcode(opcode, Op::Capability) => match capability(&instruction.words) {
                Some(CAPABILITY_SPLIT_BARRIER_EXT) if !supports.split_barrier => {
                    lower_split = true;
                }
                Some(CAPABILITY_ABORT_KHR) if !supports.shader_abort => lower_abort = true,
                Some(CAPABILITY_CONSTANT_DATA_KHR) if !supports.constant_data => {
                    lower_constant = true;
                }
                Some(CAPABILITY_REPLICATED_COMPOSITES_EXT) if !supports.replicated_composites => {
                    lower_replicated = true;
                }
                Some(CAPABILITY_FMA_KHR) if !supports.shader_fma => lower_fma = true,
                Some(CAPABILITY_SHADER_EARLY_AND_LATE_FRAGMENT_TESTS_EXT)
                    if !supports.early_late_fragment_tests_ext =>
                {
                    lower_early_late_ext = true;
                }
                Some(CAPABILITY_EXPECT_ASSUME_KHR) if !supports.expect_assume => {
                    lower_expect_assume = true;
                }
                _ => {}
            },
            opcode if is_opcode(opcode, Op::Extension) => {
                if !supports.split_barrier
                    && extension_matches(&instruction.words, &["SPV_EXT_split_barrier"])
                {
                    lower_split = true;
                }
                if !supports.shader_abort
                    && extension_matches(&instruction.words, &["SPV_KHR_abort"])
                {
                    lower_abort = true;
                }
                if !supports.constant_data
                    && extension_matches(&instruction.words, &["SPV_KHR_constant_data"])
                {
                    lower_constant = true;
                }
                if !supports.replicated_composites
                    && extension_matches(&instruction.words, &["SPV_EXT_replicated_composites"])
                {
                    lower_replicated = true;
                }
                if !supports.shader_fma && extension_matches(&instruction.words, &["SPV_KHR_fma"]) {
                    lower_fma = true;
                }
                if !supports.early_late_fragment_tests_ext
                    && extension_matches(
                        &instruction.words,
                        &["SPV_EXT_shader_early_and_late_fragment_tests"],
                    )
                {
                    lower_early_late_ext = true;
                }
                if !supports.early_late_fragment_tests_amd
                    && extension_matches(
                        &instruction.words,
                        &["SPV_AMD_shader_early_and_late_fragment_tests"],
                    )
                {
                    lower_early_late_amd = true;
                }
                if !supports.expect_assume
                    && extension_matches(&instruction.words, &["SPV_KHR_expect_assume"])
                {
                    lower_expect_assume = true;
                }
            }
            opcode if is_opcode(opcode, Op::ExecutionMode) => {
                if instruction.words.get(2)
                    == Some(&EXECUTION_MODE_EARLY_AND_LATE_FRAGMENT_TESTS_EXT)
                    && !supports.early_late_fragment_tests_ext
                {
                    lower_early_late_ext = true;
                }
                if instruction.words.get(2)
                    == Some(&EXECUTION_MODE_EARLY_AND_LATE_FRAGMENT_TESTS_AMD)
                    && !supports.early_late_fragment_tests_amd
                {
                    lower_early_late_amd = true;
                }
            }
            OP_CONTROL_BARRIER_ARRIVE_EXT | OP_CONTROL_BARRIER_WAIT_EXT
                if !supports.split_barrier =>
            {
                lower_split = true;
            }
            OP_ABORT_KHR if !supports.shader_abort => lower_abort = true,
            OP_CONSTANT_DATA_KHR | OP_SPEC_CONSTANT_DATA_KHR if !supports.constant_data => {
                lower_constant = true;
            }
            OP_CONSTANT_COMPOSITE_REPLICATE_EXT
            | OP_SPEC_CONSTANT_COMPOSITE_REPLICATE_EXT
            | OP_COMPOSITE_CONSTRUCT_REPLICATE_EXT
                if !supports.replicated_composites =>
            {
                lower_replicated = true;
            }
            OP_FMA_KHR if !supports.shader_fma => lower_fma = true,
            OP_ASSUME_TRUE_KHR | OP_EXPECT_KHR if !supports.expect_assume => {
                lower_expect_assume = true;
            }
            _ => {}
        }
    }
    if !lower_split
        && !lower_abort
        && !lower_constant
        && !lower_replicated
        && !lower_fma
        && !lower_early_late_ext
        && !lower_early_late_amd
        && !lower_expect_assume
    {
        return Ok(None);
    }

    let mut int_types: HashMap<u32, IntegerType> = HashMap::new();
    let mut array_types: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut vector_counts: HashMap<u32, u32> = HashMap::new();
    let mut matrix_counts: HashMap<u32, u32> = HashMap::new();
    let mut struct_counts: HashMap<u32, u32> = HashMap::new();
    let mut spec_constants: HashSet<u32> = HashSet::new();
    let mut constants: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut lowered_spec_ids: HashSet<u32> = HashSet::new();
    for instruction in &instructions {
        let words = &instruction.words;
        if is_opcode(instruction.opcode, Op::TypeInt) && words.len() >= 4 {
            int_types.insert(words[1], IntegerType { width: words[2] });
        } else if is_opcode(instruction.opcode, Op::TypeArray) && words.len() >= 4 {
            array_types.insert(words[1], (words[2], words[3]));
        } else if is_opcode(instruction.opcode, Op::TypeVector) && words.len() >= 4 {
            vector_counts.insert(words[1], words[3]);
        } else if is_opcode(instruction.opcode, Op::TypeMatrix) && words.len() >= 4 {
            matrix_counts.insert(words[1], words[3]);
        } else if is_opcode(instruction.opcode, Op::TypeStruct) && words.len() >= 2 {
            struct_counts.insert(words[1], words.len() as u32 - 2);
        } else if is_opcode(instruction.opcode, Op::Constant)
            || is_opcode(instruction.opcode, Op::SpecConstant)
        {
            if is_opcode(instruction.opcode, Op::SpecConstant)
                && let Some(id) = words.get(2).copied()
            {
                spec_constants.insert(id);
            }
            if let Some((_, id, literals)) = parse_constant(words) {
                constants.insert(id, literals);
            }
        } else if instruction.opcode == OP_SPEC_CONSTANT_DATA_KHR
            && lower_constant
            && let Some(id) = words.get(2).copied()
        {
            lowered_spec_ids.insert(id);
        }
    }
    let component_count = |type_id: u32| -> Result<u32> {
        if let Some(count) = vector_counts.get(&type_id) {
            return Ok(*count);
        }
        if let Some(count) = matrix_counts.get(&type_id) {
            return Ok(*count);
        }
        if let Some(count) = struct_counts.get(&type_id) {
            return Ok(*count);
        }
        if let Some((_, length_id)) = array_types.get(&type_id) {
            if spec_constants.contains(length_id) {
                return Err(Error::Lowering(
                    "replicated composite array length is a specialization constant".to_owned(),
                ));
            }
            let length = constants
                .get(length_id)
                .and_then(|literals| constant_value(literals, 32))
                .ok_or_else(|| {
                    Error::Lowering(format!(
                        "replicated composite array length %{length_id} has no literal value"
                    ))
                })?;
            return u32::try_from(length).map_err(|_| {
                Error::Lowering(
                    "replicated composite array length exceeds addressable size".to_owned(),
                )
            });
        }
        Err(Error::Lowering(format!(
            "replicated composite result type %{type_id} is not a statically sized composite"
        )))
    };
    let mut element_constants: HashMap<(u32, u64), u32> = HashMap::new();
    for instruction in &instructions {
        if is_opcode(instruction.opcode, Op::Constant)
            && let Some((ty, id, literals)) = parse_constant(&instruction.words)
            && let Some(int) = int_types.get(&ty)
            && let Some(value) = constant_value(&literals, int.width)
        {
            element_constants.entry((ty, value)).or_insert(id);
        }
    }
    let mut bound = *words.get(3).unwrap_or(&1);
    let mut output = Vec::new();
    for instruction in &instructions {
        match instruction.opcode {
            opcode if is_opcode(opcode, Op::Capability) => {
                let skip = capability(&instruction.words).is_some_and(|value| {
                    (value == CAPABILITY_SPLIT_BARRIER_EXT && lower_split)
                        || (value == CAPABILITY_ABORT_KHR && lower_abort)
                        || (value == CAPABILITY_CONSTANT_DATA_KHR && lower_constant)
                        || (value == CAPABILITY_REPLICATED_COMPOSITES_EXT && lower_replicated)
                        || (value == CAPABILITY_FMA_KHR && lower_fma)
                        || (value == CAPABILITY_SHADER_EARLY_AND_LATE_FRAGMENT_TESTS_EXT
                            && lower_early_late_ext)
                        || (value == CAPABILITY_EXPECT_ASSUME_KHR && lower_expect_assume)
                });
                if skip {
                    continue;
                }
            }
            opcode if is_opcode(opcode, Op::Extension) => {
                let skip = (lower_split
                    && extension_matches(&instruction.words, &["SPV_EXT_split_barrier"]))
                    || (lower_abort && extension_matches(&instruction.words, &["SPV_KHR_abort"]))
                    || (lower_constant
                        && extension_matches(&instruction.words, &["SPV_KHR_constant_data"]))
                    || (lower_replicated
                        && extension_matches(
                            &instruction.words,
                            &["SPV_EXT_replicated_composites"],
                        ))
                    || (lower_fma && extension_matches(&instruction.words, &["SPV_KHR_fma"]))
                    || (lower_early_late_ext
                        && extension_matches(
                            &instruction.words,
                            &["SPV_EXT_shader_early_and_late_fragment_tests"],
                        ))
                    || (lower_early_late_amd
                        && extension_matches(
                            &instruction.words,
                            &["SPV_AMD_shader_early_and_late_fragment_tests"],
                        ))
                    || (lower_expect_assume
                        && extension_matches(&instruction.words, &["SPV_KHR_expect_assume"]));
                if skip {
                    continue;
                }
            }
            opcode
                if is_opcode(opcode, Op::ExecutionMode)
                    && ((lower_early_late_ext
                        && instruction.words.get(2)
                            == Some(&EXECUTION_MODE_EARLY_AND_LATE_FRAGMENT_TESTS_EXT))
                        || (lower_early_late_amd
                            && instruction.words.get(2)
                                == Some(&EXECUTION_MODE_EARLY_AND_LATE_FRAGMENT_TESTS_AMD))) =>
            {
                continue;
            }
            OP_CONTROL_BARRIER_ARRIVE_EXT if lower_split => {
                output.extend_from_slice(&make_instruction(Op::Nop as u32, &[]));
                continue;
            }
            OP_CONTROL_BARRIER_WAIT_EXT if lower_split => {
                let mut wait = instruction.words.clone();
                wait[0] = (wait[0] & 0xffff_0000) | Op::ControlBarrier as u32;
                output.extend_from_slice(&wait);
                continue;
            }
            OP_ABORT_KHR if lower_abort => {
                output.extend_from_slice(&make_instruction(Op::Unreachable as u32, &[]));
                continue;
            }
            OP_CONSTANT_COMPOSITE_REPLICATE_EXT
            | OP_SPEC_CONSTANT_COMPOSITE_REPLICATE_EXT
            | OP_COMPOSITE_CONSTRUCT_REPLICATE_EXT
                if lower_replicated =>
            {
                let source = &instruction.words;
                if source.len() != 4 {
                    return Err(Error::Lowering(
                        "replicated composite instruction has wrong operand count".to_owned(),
                    ));
                }
                let result_type = source[1];
                let result_id = source[2];
                let value = source[3];
                let count = component_count(result_type)?;
                let opcode = match instruction.opcode {
                    OP_CONSTANT_COMPOSITE_REPLICATE_EXT => Op::ConstantComposite as u32,
                    OP_SPEC_CONSTANT_COMPOSITE_REPLICATE_EXT => Op::SpecConstantComposite as u32,
                    OP_COMPOSITE_CONSTRUCT_REPLICATE_EXT => Op::CompositeConstruct as u32,
                    _ => unreachable!("matched replicated composite opcode"),
                };
                let mut operands = Vec::with_capacity(count as usize + 2);
                operands.push(result_type);
                operands.push(result_id);
                for _ in 0..count {
                    operands.push(value);
                }
                output.extend_from_slice(&make_instruction(opcode, &operands));
                continue;
            }
            OP_FMA_KHR if lower_fma => {
                let source = &instruction.words;
                if source.len() != 6 {
                    return Err(Error::Lowering(
                        "fused multiply-add instruction has wrong operand count".to_owned(),
                    ));
                }
                let result_type = source[1];
                let result_id = source[2];
                let intermediate = bound;
                bound = bound
                    .checked_add(1)
                    .ok_or_else(|| Error::Lowering("shader id bound overflowed".to_owned()))?;
                output.extend_from_slice(&make_instruction(
                    Op::FMul as u32,
                    &[result_type, intermediate, source[3], source[4]],
                ));
                output.extend_from_slice(&make_instruction(
                    Op::FAdd as u32,
                    &[result_type, result_id, intermediate, source[5]],
                ));
                continue;
            }
            OP_ASSUME_TRUE_KHR if lower_expect_assume => {
                output.extend_from_slice(&make_instruction(Op::Nop as u32, &[]));
                continue;
            }
            OP_EXPECT_KHR if lower_expect_assume => {
                let source = &instruction.words;
                if source.len() != 5 {
                    return Err(Error::Lowering(
                        "expect instruction has wrong operand count".to_owned(),
                    ));
                }
                output.extend_from_slice(&make_instruction(
                    Op::CopyObject as u32,
                    &[source[1], source[2], source[3]],
                ));
                continue;
            }
            OP_CONSTANT_DATA_KHR | OP_SPEC_CONSTANT_DATA_KHR if lower_constant => {
                let source = &instruction.words;
                if source.len() < 3 {
                    return Err(Error::Lowering(
                        "constant data declaration has no result".to_owned(),
                    ));
                }
                let result_type = source[1];
                let result_id = source[2];
                let (element_type, length_id) =
                    array_types.get(&result_type).copied().ok_or_else(|| {
                        Error::Lowering(format!(
                            "constant data type %{result_type} is not an array"
                        ))
                    })?;
                let int = int_types.get(&element_type).copied().ok_or_else(|| {
                    Error::Lowering(format!(
                        "constant data element type %{element_type} is not an integer"
                    ))
                })?;
                let length_literals = constants.get(&length_id).ok_or_else(|| {
                    Error::Lowering(format!(
                        "constant data array length %{length_id} has no literal value"
                    ))
                })?;
                let length = constant_value(length_literals, 32).ok_or_else(|| {
                    Error::Lowering(format!(
                        "constant data array length %{length_id} is not a 32-bit integer"
                    ))
                })?;
                let count = usize::try_from(length).map_err(|_| {
                    Error::Lowering(format!(
                        "constant data array length {length} exceeds addressable size"
                    ))
                })?;
                let values = element_values(&source[3..], int.width, count)?;
                let mut constituents = Vec::with_capacity(count);
                for value in values {
                    let id = match element_constants.get(&(element_type, value)).copied() {
                        Some(id) => id,
                        None => {
                            let id = bound;
                            bound = bound.checked_add(1).ok_or_else(|| {
                                Error::Lowering("shader id bound overflowed".to_owned())
                            })?;
                            let literals = constant_words(int.width, value);
                            let mut operands = vec![element_type, id];
                            operands.extend_from_slice(&literals);
                            output.extend_from_slice(&make_instruction(
                                Op::Constant as u32,
                                &operands,
                            ));
                            element_constants.insert((element_type, value), id);
                            id
                        }
                    };
                    constituents.push(id);
                }
                let mut operands = vec![result_type, result_id];
                operands.extend_from_slice(&constituents);
                output
                    .extend_from_slice(&make_instruction(Op::ConstantComposite as u32, &operands));
                continue;
            }
            _ => {}
        }
        if lower_constant
            && let Some((target, _, decoration)) = decoration_operand(&instruction.words)
        {
            if decoration == DECORATION_UTF_ENCODED_KHR {
                continue;
            }
            if decoration == DECORATION_SPEC_ID
                && target.is_some_and(|id| lowered_spec_ids.contains(&id))
            {
                continue;
            }
        }
        output.extend_from_slice(&instruction.words);
    }
    let mut result = words[..5].to_vec();
    result[3] = result[3].max(bound);
    result.extend_from_slice(&output);
    Ok(Some(result))
}
