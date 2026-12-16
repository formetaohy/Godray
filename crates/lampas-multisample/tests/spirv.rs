use std::collections::{BTreeMap, BTreeSet};

use lampas_multisample::{
    EXTRACT_COLOR_SPIRV, EXTRACT_DEPTH_SPIRV, EXTRACT_STENCIL_SPIRV, RESTORE_COLOR_FRAG_SPIRV,
    RESTORE_DEPTH_FRAG_SPIRV, RESTORE_DEPTH_VERT_SPIRV, SAMPLE_EXTERNAL_SPIRV,
};

const OP_ENTRY_POINT: u32 = 15;
const OP_EXECUTION_MODE: u32 = 16;
const OP_TYPE_POINTER: u32 = 32;
const OP_TYPE_STRUCT: u32 = 30;
const OP_VARIABLE: u32 = 59;
const OP_DECORATE: u32 = 71;
const OP_MEMBER_DECORATE: u32 = 72;
const DECORATION_BINDING: u32 = 33;
const DECORATION_DESCRIPTOR_SET: u32 = 34;
const DECORATION_OFFSET: u32 = 35;
const STORAGE_PUSH_CONSTANT: u32 = 9;

type ModuleCase = (&'static [u8], Vec<(u32, u32)>, Option<u32>);

fn parse_module(bytes: &[u8]) -> (Vec<u32>, Vec<(u32, Vec<u32>)>) {
    assert!(bytes.len() >= 20);
    assert_eq!(bytes.len() % 4, 0);
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    assert_eq!(words[0], 0x0723_0203);
    assert!(words[3] > 0);
    let mut instructions = Vec::new();
    let mut index = 5;
    while index < words.len() {
        let word = words[index];
        let count = (word >> 16) as usize;
        let opcode = word & 0xFFFF;
        assert!(count >= 1);
        assert!(index + count <= words.len());
        instructions.push((opcode, words[index + 1..index + count].to_vec()));
        index += count;
    }
    (words, instructions)
}

fn decode_string(words: &[u32]) -> (String, usize) {
    let mut bytes = Vec::new();
    let mut consumed = 0;
    for word in words {
        consumed += 1;
        let chunk = word.to_le_bytes();
        if let Some(position) = chunk.iter().position(|byte| *byte == 0) {
            bytes.extend_from_slice(&chunk[..position]);
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    (String::from_utf8(bytes).unwrap(), consumed)
}

fn entry_points(instructions: &[(u32, Vec<u32>)]) -> Vec<(u32, String)> {
    instructions
        .iter()
        .filter(|(opcode, _)| *opcode == OP_ENTRY_POINT)
        .map(|(_, operands)| {
            let (name, _) = decode_string(&operands[2..]);
            (operands[0], name)
        })
        .collect()
}

fn execution_modes(instructions: &[(u32, Vec<u32>)]) -> Vec<(u32, u32, Vec<u32>)> {
    instructions
        .iter()
        .filter(|(opcode, _)| *opcode == OP_EXECUTION_MODE)
        .map(|(_, operands)| (operands[0], operands[1], operands[2..].to_vec()))
        .collect()
}

fn descriptor_bindings(instructions: &[(u32, Vec<u32>)]) -> Vec<(u32, u32)> {
    let mut sets = BTreeMap::new();
    let mut bindings = BTreeMap::new();
    for (opcode, operands) in instructions {
        if *opcode != OP_DECORATE {
            continue;
        }
        match operands.get(1).copied() {
            Some(DECORATION_DESCRIPTOR_SET) => {
                sets.insert(operands[0], operands[2]);
            }
            Some(DECORATION_BINDING) => {
                bindings.insert(operands[0], operands[2]);
            }
            _ => {}
        }
    }
    sets.into_iter()
        .filter_map(|(target, set)| bindings.get(&target).map(|binding| (set, *binding)))
        .collect()
}

fn push_constant_bytes(instructions: &[(u32, Vec<u32>)]) -> Option<u32> {
    let mut pointers = BTreeMap::new();
    let mut structs = BTreeMap::new();
    let mut offsets = BTreeMap::new();
    let mut push_variables = Vec::new();
    for (opcode, operands) in instructions {
        match *opcode {
            OP_TYPE_POINTER => {
                pointers.insert(operands[0], operands[2]);
            }
            OP_TYPE_STRUCT => {
                structs.insert(operands[0], operands[1..].to_vec());
            }
            OP_MEMBER_DECORATE => {
                if operands[2] == DECORATION_OFFSET {
                    offsets.insert((operands[0], operands[1]), operands[3]);
                }
            }
            OP_VARIABLE if operands[2] == STORAGE_PUSH_CONSTANT => {
                push_variables.push(operands[0]);
            }
            _ => {}
        }
    }
    if push_variables.is_empty() {
        return None;
    }
    let mut pending = Vec::new();
    for variable_type in push_variables {
        pending.push(*pointers.get(&variable_type).unwrap());
    }
    let mut visited = BTreeSet::new();
    let mut maximum = 0;
    while let Some(type_id) = pending.pop() {
        if !visited.insert(type_id) {
            continue;
        }
        if let Some(members) = structs.get(&type_id) {
            for (index, member) in members.iter().enumerate() {
                let offset = offsets.get(&(type_id, index as u32)).copied().unwrap_or(0);
                maximum = maximum.max(offset);
                pending.push(*member);
            }
        }
    }
    Some(maximum + 4)
}

#[test]
fn spirv_modules_have_valid_headers_stages_and_entry_points() {
    let modules: [(&[u8], u32, bool); 7] = [
        (EXTRACT_COLOR_SPIRV, 5, true),
        (EXTRACT_DEPTH_SPIRV, 5, true),
        (EXTRACT_STENCIL_SPIRV, 5, true),
        (SAMPLE_EXTERNAL_SPIRV, 5, true),
        (RESTORE_COLOR_FRAG_SPIRV, 4, false),
        (RESTORE_DEPTH_VERT_SPIRV, 0, false),
        (RESTORE_DEPTH_FRAG_SPIRV, 4, false),
    ];
    let mut parsed = Vec::new();
    for (bytes, stage, compute) in modules {
        let (words, instructions) = parse_module(bytes);
        parsed.push(words);
        let entries = entry_points(&instructions);
        assert_eq!(entries, vec![(stage, "main".to_owned())]);
        if compute {
            assert!(
                execution_modes(&instructions)
                    .iter()
                    .any(|(_, mode, operands)| *mode == 17
                        && (operands == &[256, 1, 1] || operands == &[64, 1, 1]))
            );
        }
    }
    for left in 0..parsed.len() {
        for right in left + 1..parsed.len() {
            assert_ne!(parsed[left], parsed[right]);
        }
    }
}

#[test]
fn spirv_interfaces_declare_descriptor_bindings_and_push_constant_offsets() {
    let cases: [ModuleCase; 7] = [
        (EXTRACT_COLOR_SPIRV, vec![(0, 0), (0, 1)], Some(32)),
        (EXTRACT_DEPTH_SPIRV, vec![(0, 0), (0, 1)], Some(32)),
        (EXTRACT_STENCIL_SPIRV, vec![(0, 0), (0, 1)], Some(32)),
        (
            SAMPLE_EXTERNAL_SPIRV,
            vec![(0, 0), (0, 1), (0, 2)],
            Some(32),
        ),
        (RESTORE_COLOR_FRAG_SPIRV, vec![(0, 0)], Some(24)),
        (RESTORE_DEPTH_VERT_SPIRV, vec![], None),
        (RESTORE_DEPTH_FRAG_SPIRV, vec![(0, 0)], Some(24)),
    ];
    for (bytes, expected_bindings, expected_push) in cases {
        let (_, instructions) = parse_module(bytes);
        assert_eq!(descriptor_bindings(&instructions), expected_bindings);
        assert_eq!(push_constant_bytes(&instructions), expected_push);
    }
}
