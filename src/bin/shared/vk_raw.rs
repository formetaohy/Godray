const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 200, 0];

fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn pack_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

pub fn spirv_extensions() -> Vec<u32> {
    const OP_NAME: u32 = 5;
    const OP_EXTENSION: u32 = 10;
    const OP_MEMORY_MODEL: u32 = 14;
    const OP_ENTRY_POINT: u32 = 15;
    const OP_EXECUTION_MODE: u32 = 16;
    const OP_CAPABILITY: u32 = 17;
    const OP_TYPE_VOID: u32 = 19;
    const OP_TYPE_INT: u32 = 21;
    const OP_TYPE_ARRAY: u32 = 28;
    const OP_TYPE_STRUCT: u32 = 30;
    const OP_TYPE_POINTER: u32 = 32;
    const OP_TYPE_FUNCTION: u32 = 33;
    const OP_CONSTANT: u32 = 43;
    const OP_FUNCTION: u32 = 54;
    const OP_FUNCTION_END: u32 = 56;
    const OP_VARIABLE: u32 = 59;
    const OP_LOAD: u32 = 61;
    const OP_STORE: u32 = 62;
    const OP_ACCESS_CHAIN: u32 = 65;
    const OP_DECORATE: u32 = 71;
    const OP_MEMBER_DECORATE: u32 = 72;
    const OP_LABEL: u32 = 248;
    const OP_RETURN: u32 = 253;
    const OP_CONSTANT_DATA: u32 = 5147;
    const OP_SPEC_CONSTANT_DATA: u32 = 5148;
    const OP_ARRIVE: u32 = 6142;
    const OP_WAIT: u32 = 6143;
    const DECORATION_SPEC_ID: u32 = 1;
    const DECORATION_BLOCK: u32 = 2;
    const DECORATION_BINDING: u32 = 33;
    const DECORATION_DESCRIPTOR_SET: u32 = 34;
    const DECORATION_OFFSET: u32 = 35;
    const DECORATION_UTF_ENCODED_KHR: u32 = 5145;
    const STORAGE_CLASS_WORKGROUP: u32 = 4;
    const STORAGE_CLASS_STORAGE_BUFFER: u32 = 12;
    let mut words = HEADER.to_vec();
    words.extend(inst(OP_CAPABILITY, &[1]));
    words.extend(inst(OP_CAPABILITY, &[39]));
    words.extend(inst(OP_CAPABILITY, &[6141]));
    words.extend(inst(OP_CAPABILITY, &[5146]));
    for name in ["SPV_EXT_split_barrier", "SPV_KHR_constant_data"] {
        let operands = pack_name(name);
        words.extend(inst(OP_EXTENSION, &operands));
    }
    words.extend(inst(OP_MEMORY_MODEL, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[41, 42]);
    words.extend(inst(OP_ENTRY_POINT, &entry));
    words.extend(inst(OP_EXECUTION_MODE, &[1, 17, 4, 1, 1]));
    let mut name = vec![10];
    name.extend(pack_name("greeting"));
    words.extend(inst(OP_NAME, &name));
    words.extend(inst(OP_DECORATE, &[8, DECORATION_UTF_ENCODED_KHR]));
    words.extend(inst(OP_DECORATE, &[15, DECORATION_UTF_ENCODED_KHR]));
    words.extend(inst(OP_DECORATE, &[14, DECORATION_SPEC_ID, 0]));
    words.extend(inst(OP_DECORATE, &[40, DECORATION_BLOCK]));
    words.extend(inst(OP_MEMBER_DECORATE, &[40, 0, DECORATION_OFFSET, 0]));
    words.extend(inst(OP_DECORATE, &[41, DECORATION_DESCRIPTOR_SET, 0]));
    words.extend(inst(OP_DECORATE, &[41, DECORATION_BINDING, 0]));
    words.extend(inst(OP_TYPE_VOID, &[2]));
    words.extend(inst(OP_TYPE_INT, &[4, 32, 0]));
    words.extend(inst(OP_TYPE_INT, &[5, 8, 0]));
    words.extend(inst(OP_CONSTANT, &[4, 6, 6]));
    words.extend(inst(OP_CONSTANT, &[4, 7, 2]));
    words.extend(inst(OP_CONSTANT, &[4, 9, 0]));
    words.extend(inst(OP_CONSTANT, &[4, 12, 2]));
    words.extend(inst(OP_CONSTANT, &[4, 13, 0x104]));
    words.extend(inst(OP_CONSTANT, &[4, 46, 0x102]));
    words.extend(inst(OP_TYPE_ARRAY, &[8, 5, 6]));
    words.extend(inst(OP_TYPE_ARRAY, &[15, 5, 7]));
    words.extend(inst(OP_CONSTANT_DATA, &[8, 10, 0x6c6c_6568, 0x0000_006f]));
    words.extend(inst(OP_SPEC_CONSTANT_DATA, &[15, 14, 0x0000_7525]));
    words.extend(inst(OP_TYPE_STRUCT, &[40, 4]));
    words.extend(inst(
        OP_TYPE_POINTER,
        &[29, STORAGE_CLASS_STORAGE_BUFFER, 4],
    ));
    words.extend(inst(
        OP_TYPE_POINTER,
        &[30, STORAGE_CLASS_STORAGE_BUFFER, 40],
    ));
    words.extend(inst(OP_TYPE_POINTER, &[31, STORAGE_CLASS_WORKGROUP, 4]));
    words.extend(inst(OP_TYPE_FUNCTION, &[3, 2]));
    words.extend(inst(OP_VARIABLE, &[30, 41, STORAGE_CLASS_STORAGE_BUFFER]));
    words.extend(inst(OP_VARIABLE, &[31, 42, STORAGE_CLASS_WORKGROUP]));
    words.extend(inst(OP_FUNCTION, &[2, 1, 0, 3]));
    words.extend(inst(OP_LABEL, &[50]));
    words.extend(inst(OP_ACCESS_CHAIN, &[29, 43, 41, 9]));
    words.extend(inst(OP_LOAD, &[4, 44, 43]));
    words.extend(inst(OP_STORE, &[43, 44]));
    words.extend(inst(OP_STORE, &[42, 44]));
    words.extend(inst(OP_ARRIVE, &[12, 12, 13]));
    words.extend(inst(OP_WAIT, &[12, 12, 46]));
    words.extend(inst(OP_LOAD, &[4, 45, 42]));
    words.extend(inst(OP_STORE, &[43, 45]));
    words.extend(inst(OP_RETURN, &[]));
    words.extend(inst(OP_FUNCTION_END, &[]));
    words
}

pub fn shader_abort() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [1u32, 5120, 5146] {
        words.extend(inst(17, &[capability]));
    }
    for name in ["SPV_KHR_abort", "SPV_KHR_constant_data"] {
        let operands = pack_name(name);
        words.extend(inst(10, &operands));
    }
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[8, 5145]));
    words.extend(inst(19, &[2]));
    words.extend(inst(33, &[3, 2]));
    words.extend(inst(21, &[4, 32, 0]));
    words.extend(inst(21, &[5, 8, 0]));
    words.extend(inst(43, &[4, 6, 6]));
    words.extend(inst(28, &[8, 5, 6]));
    words.extend(inst(5147, &[8, 9, 0x726f_6261, 0x0000_0074]));
    words.extend(inst(30, &[10, 8]));
    words.extend(inst(44, &[10, 11, 9]));
    words.extend(inst(54, &[2, 1, 0, 3]));
    words.extend(inst(248, &[20]));
    words.extend(inst(5121, &[10, 11]));
    words.extend(inst(56, &[]));
    words
}

pub fn spirv_cooperative(
    maintenance1: bool,
    cooperative_matrix2: bool,
    decode_vector: bool,
    layouts_arm: bool,
) -> Vec<u32> {
    const OP_CAPABILITY: u32 = 17;
    const OP_EXTENSION: u32 = 10;
    const OP_MEMORY_MODEL: u32 = 14;
    const OP_ENTRY_POINT: u32 = 15;
    const OP_EXECUTION_MODE: u32 = 16;
    const OP_TYPE_VOID: u32 = 19;
    const OP_TYPE_FUNCTION: u32 = 33;
    const OP_FUNCTION: u32 = 54;
    const OP_FUNCTION_END: u32 = 56;
    const OP_LABEL: u32 = 248;
    const OP_RETURN: u32 = 253;
    let mut words = HEADER.to_vec();
    let mut capabilities = vec![1u32, 5345, 6022];
    let mut extensions = vec!["SPV_KHR_cooperative_matrix"];
    if maintenance1 {
        capabilities.extend([5429, 5430, 5432, 5438]);
        extensions.push("SPV_EXT_cooperative_matrix_maintenance1");
    }
    if cooperative_matrix2 {
        capabilities.extend([5431, 5433, 5434, 5439]);
        extensions.extend(["SPV_NV_cooperative_matrix2", "SPV_NV_tensor_addressing"]);
    }
    if decode_vector {
        capabilities.extend([5434, 5447]);
        extensions.push("SPV_NV_cooperative_matrix_decode_vector");
    }
    if layouts_arm {
        capabilities.push(4201);
        extensions.push("SPV_ARM_cooperative_matrix_layouts");
    }
    capabilities.sort_unstable();
    capabilities.dedup();
    for capability in capabilities {
        words.extend(inst(OP_CAPABILITY, &[capability]));
    }
    for name in extensions {
        let operands = pack_name(name);
        words.extend(inst(OP_EXTENSION, &operands));
    }
    words.extend(inst(OP_MEMORY_MODEL, &[0, 3]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(OP_ENTRY_POINT, &entry));
    words.extend(inst(OP_EXECUTION_MODE, &[1, 17, 1, 1, 1]));
    words.extend(inst(OP_TYPE_VOID, &[2]));
    words.extend(inst(OP_TYPE_FUNCTION, &[3, 2]));
    words.extend(inst(OP_FUNCTION, &[2, 1, 0, 3]));
    words.extend(inst(OP_LABEL, &[4]));
    words.extend(inst(OP_RETURN, &[]));
    words.extend(inst(OP_FUNCTION_END, &[]));
    words
}

pub fn spirv_types() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [
        1u32, 9, 11, 5116, 4212, 4228, 4229, 4230, 4231, 4232, 6024, 6030, 5426, 5414,
    ] {
        words.extend(inst(17, &[capability]));
    }
    for name in [
        "SPV_KHR_bfloat16",
        "SPV_EXT_float8",
        "SPV_EXT_ocp_microscaling_types",
        "SPV_EXT_replicated_composites",
        "SPV_KHR_fma",
        "SPV_EXT_shader_64bit_indexing",
        "SPV_NV_raw_access_chains",
    ] {
        let operands = pack_name(name);
        words.extend(inst(10, &operands));
    }
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.push(30);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(16, &[1, 5427]));
    words.extend(inst(71, &[16, 6, 4]));
    words.extend(inst(71, &[17, 2]));
    words.extend(inst(72, &[17, 0, 35, 0]));
    words.extend(inst(71, &[30, 34, 0]));
    words.extend(inst(71, &[30, 33, 0]));
    words.extend(inst(19, &[2]));
    words.extend(inst(33, &[3, 2]));
    words.extend(inst(21, &[4, 32, 0]));
    words.extend(inst(21, &[5, 64, 0]));
    words.extend(inst(22, &[6, 32]));
    words.extend(inst(23, &[7, 6, 4]));
    words.extend(inst(22, &[8, 16, 0]));
    words.extend(inst(22, &[9, 8, 4214]));
    words.extend(inst(22, &[10, 8, 4215]));
    words.extend(inst(22, &[11, 6, 4223]));
    words.extend(inst(22, &[12, 6, 4224]));
    words.extend(inst(22, &[13, 4, 4225]));
    words.extend(inst(22, &[14, 8, 4226]));
    words.extend(inst(22, &[15, 8, 4227]));
    words.extend(inst(29, &[16, 4]));
    words.extend(inst(30, &[17, 16]));
    words.extend(inst(32, &[18, 12, 17]));
    words.extend(inst(32, &[19, 12, 4]));
    for (id, value) in [
        (20u32, 0u32),
        (21, 1),
        (22, 4),
        (23, 2),
        (29, 3),
        (31, 4),
        (32, 5),
        (33, 6),
        (34, 7),
        (35, 8),
    ] {
        words.extend(inst(43, &[4, id, value]));
    }
    words.extend(inst(43, &[5, 28, 0, 0]));
    words.extend(inst(43, &[6, 25, 0x3f80_0000]));
    words.extend(inst(43, &[6, 26, 0x4000_0000]));
    words.extend(inst(43, &[6, 27, 0x4040_0000]));
    words.extend(inst(4461, &[7, 62, 25]));
    words.extend(inst(59, &[18, 30, 12]));
    words.extend(inst(54, &[2, 1, 0, 3]));
    words.extend(inst(248, &[40]));
    words.extend(inst(115, &[8, 50, 25]));
    words.extend(inst(115, &[6, 51, 50]));
    words.extend(inst(124, &[4, 52, 51]));
    words.extend(inst(115, &[9, 53, 25]));
    words.extend(inst(115, &[10, 54, 25]));
    words.extend(inst(115, &[6, 55, 53]));
    words.extend(inst(115, &[6, 56, 54]));
    words.extend(inst(124, &[4, 57, 55]));
    words.extend(inst(124, &[4, 58, 56]));
    words.extend(inst(4427, &[6, 60, 25, 26, 27]));
    words.extend(inst(124, &[4, 61, 60]));
    words.extend(inst(4463, &[7, 63, 26]));
    words.extend(inst(81, &[6, 64, 62, 0]));
    words.extend(inst(81, &[6, 65, 63, 1]));
    words.extend(inst(124, &[4, 66, 64]));
    words.extend(inst(124, &[4, 67, 65]));
    words.extend(inst(68, &[5, 68, 30, 0]));
    words.extend(inst(113, &[4, 69, 68]));
    words.extend(inst(65, &[19, 70, 30, 20, 28]));
    words.extend(inst(65, &[19, 72, 30, 20, 20]));
    words.extend(inst(62, &[72, 52]));
    words.extend(inst(65, &[19, 73, 30, 20, 21]));
    words.extend(inst(62, &[73, 57]));
    words.extend(inst(65, &[19, 74, 30, 20, 23]));
    words.extend(inst(62, &[74, 58]));
    words.extend(inst(65, &[19, 75, 30, 20, 29]));
    words.extend(inst(62, &[75, 61]));
    words.extend(inst(65, &[19, 76, 30, 20, 31]));
    words.extend(inst(62, &[76, 66]));
    words.extend(inst(65, &[19, 77, 30, 20, 32]));
    words.extend(inst(62, &[77, 67]));
    words.extend(inst(65, &[19, 78, 30, 20, 33]));
    words.extend(inst(62, &[78, 69]));
    words.extend(inst(61, &[4, 79, 70]));
    words.extend(inst(65, &[19, 80, 30, 20, 34]));
    words.extend(inst(62, &[80, 79]));
    words.extend(inst(5398, &[19, 81, 30, 22, 21, 20]));
    words.extend(inst(61, &[4, 82, 81]));
    words.extend(inst(65, &[19, 83, 30, 20, 35]));
    words.extend(inst(62, &[83, 82]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}
