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

pub fn spirv_cooperative(rows: u32, columns: u32, depth: u32, subgroup_size: u32) -> Vec<u32> {
    fn new_id(next: &mut u32) -> u32 {
        let id = *next;
        *next += 1;
        id
    }

    fn constant(types: &mut Vec<u32>, id: u32, ty: u32, value: u32) {
        types.extend(inst(43, &[ty, id, value]));
    }

    let mut next = 1u32;
    let main_id = new_id(&mut next);
    let ssbo_id = new_id(&mut next);
    let mut types = Vec::new();
    let mut functions = Vec::new();
    let void_ty = new_id(&mut next);
    types.extend(inst(19, &[void_ty]));
    let main_fn_ty = new_id(&mut next);
    types.extend(inst(33, &[main_fn_ty, void_ty]));
    let u32_ty = new_id(&mut next);
    types.extend(inst(21, &[u32_ty, 32, 0]));
    let f16_ty = new_id(&mut next);
    types.extend(inst(22, &[f16_ty, 16]));
    let uvec2_ty = new_id(&mut next);
    types.extend(inst(23, &[uvec2_ty, u32_ty, 2]));
    let v2f16_ty = new_id(&mut next);
    types.extend(inst(23, &[v2f16_ty, f16_ty, 2]));
    let u32_zero = new_id(&mut next);
    constant(&mut types, u32_zero, u32_ty, 0);
    let u32_one = new_id(&mut next);
    constant(&mut types, u32_one, u32_ty, 1);
    let u32_two = new_id(&mut next);
    constant(&mut types, u32_two, u32_ty, 2);
    let u32_three = new_id(&mut next);
    constant(&mut types, u32_three, u32_ty, 3);
    let u32_rows = new_id(&mut next);
    constant(&mut types, u32_rows, u32_ty, rows);
    let u32_columns = new_id(&mut next);
    constant(&mut types, u32_columns, u32_ty, columns);
    let u32_depth = new_id(&mut next);
    constant(&mut types, u32_depth, u32_ty, depth);
    let offset_b = rows * depth;
    let offset_c = offset_b + depth * columns;
    let offset_decoded = offset_c + rows * columns;
    let offset_coord = offset_decoded + rows * depth;
    let u32_offset_b = new_id(&mut next);
    constant(&mut types, u32_offset_b, u32_ty, offset_b);
    let u32_offset_c = new_id(&mut next);
    constant(&mut types, u32_offset_c, u32_ty, offset_c);
    let u32_offset_decoded = new_id(&mut next);
    constant(&mut types, u32_offset_decoded, u32_ty, offset_decoded);
    let u32_offset_coord = new_id(&mut next);
    constant(&mut types, u32_offset_coord, u32_ty, offset_coord);
    let u32_offset_coord_y = new_id(&mut next);
    constant(&mut types, u32_offset_coord_y, u32_ty, offset_coord + 1);
    let u32_offset_length = new_id(&mut next);
    constant(&mut types, u32_offset_length, u32_ty, offset_coord + 2);
    let f16_zero = new_id(&mut next);
    constant(&mut types, f16_zero, f16_ty, 0);
    let f16_one = new_id(&mut next);
    constant(&mut types, f16_one, f16_ty, 0x3c00);
    let v2_f16_one = new_id(&mut next);
    types.extend(inst(44, &[v2f16_ty, v2_f16_one, f16_one, f16_one]));
    let arr_ty = new_id(&mut next);
    types.extend(inst(29, &[arr_ty, f16_ty]));
    let struct_ty = new_id(&mut next);
    types.extend(inst(30, &[struct_ty, arr_ty]));
    let ssbo_ptr_ty = new_id(&mut next);
    types.extend(inst(32, &[ssbo_ptr_ty, 12, struct_ty]));
    let f16_ptr_ty = new_id(&mut next);
    types.extend(inst(32, &[f16_ptr_ty, 12, f16_ty]));
    let arr_ptr_ty = new_id(&mut next);
    types.extend(inst(32, &[arr_ptr_ty, 12, arr_ty]));
    let psb_arr_ptr_ty = new_id(&mut next);
    types.extend(inst(32, &[psb_arr_ptr_ty, 5349, arr_ty]));
    types.extend(inst(59, &[ssbo_ptr_ty, ssbo_id, 12]));
    let mat_a_ty = new_id(&mut next);
    types.extend(inst(
        4456,
        &[mat_a_ty, f16_ty, u32_three, u32_rows, u32_depth, u32_zero],
    ));
    let mat_b_ty = new_id(&mut next);
    types.extend(inst(
        4456,
        &[mat_b_ty, f16_ty, u32_three, u32_depth, u32_columns, u32_one],
    ));
    let mat_acc_ty = new_id(&mut next);
    types.extend(inst(
        4456,
        &[
            mat_acc_ty,
            f16_ty,
            u32_three,
            u32_rows,
            u32_columns,
            u32_two,
        ],
    ));
    let arr2_ty = new_id(&mut next);
    types.extend(inst(28, &[arr2_ty, u32_ty, u32_two]));
    let layout_ty = new_id(&mut next);
    types.extend(inst(5370, &[layout_ty, u32_two, u32_two]));
    let add_fn_ty = new_id(&mut next);
    types.extend(inst(33, &[add_fn_ty, f16_ty, u32_ty, u32_ty, f16_ty]));
    let combine_fn_ty = new_id(&mut next);
    types.extend(inst(33, &[combine_fn_ty, f16_ty, f16_ty, f16_ty]));
    let decode_scalar_fn_ty = new_id(&mut next);
    types.extend(inst(
        33,
        &[
            decode_scalar_fn_ty,
            f16_ty,
            psb_arr_ptr_ty,
            arr2_ty,
            arr2_ty,
        ],
    ));
    let decode_vector_fn_ty = new_id(&mut next);
    types.extend(inst(
        33,
        &[
            decode_vector_fn_ty,
            v2f16_ty,
            psb_arr_ptr_ty,
            arr2_ty,
            arr2_ty,
        ],
    ));

    let add_fn = new_id(&mut next);
    let add_row = new_id(&mut next);
    let add_col = new_id(&mut next);
    let add_value = new_id(&mut next);
    let add_label = new_id(&mut next);
    let add_sum = new_id(&mut next);
    functions.extend(inst(54, &[f16_ty, add_fn, 0, add_fn_ty]));
    functions.extend(inst(55, &[u32_ty, add_row]));
    functions.extend(inst(55, &[u32_ty, add_col]));
    functions.extend(inst(55, &[f16_ty, add_value]));
    functions.extend(inst(248, &[add_label]));
    functions.extend(inst(129, &[f16_ty, add_sum, add_value, f16_one]));
    functions.extend(inst(254, &[add_sum]));
    functions.extend(inst(56, &[]));

    let combine_fn = new_id(&mut next);
    let combine_a = new_id(&mut next);
    let combine_b = new_id(&mut next);
    let combine_label = new_id(&mut next);
    let combine_sum = new_id(&mut next);
    functions.extend(inst(54, &[f16_ty, combine_fn, 0, combine_fn_ty]));
    functions.extend(inst(55, &[f16_ty, combine_a]));
    functions.extend(inst(55, &[f16_ty, combine_b]));
    functions.extend(inst(248, &[combine_label]));
    functions.extend(inst(129, &[f16_ty, combine_sum, combine_a, combine_b]));
    functions.extend(inst(254, &[combine_sum]));
    functions.extend(inst(56, &[]));

    let decode_scalar_fn = new_id(&mut next);
    let decode_scalar_ptr = new_id(&mut next);
    let decode_scalar_block = new_id(&mut next);
    let decode_scalar_in_block = new_id(&mut next);
    let decode_scalar_label = new_id(&mut next);
    functions.extend(inst(
        54,
        &[f16_ty, decode_scalar_fn, 0, decode_scalar_fn_ty],
    ));
    functions.extend(inst(55, &[psb_arr_ptr_ty, decode_scalar_ptr]));
    functions.extend(inst(55, &[arr2_ty, decode_scalar_block]));
    functions.extend(inst(55, &[arr2_ty, decode_scalar_in_block]));
    functions.extend(inst(248, &[decode_scalar_label]));
    functions.extend(inst(254, &[f16_one]));
    functions.extend(inst(56, &[]));

    let decode_vector_fn = new_id(&mut next);
    let decode_vector_ptr = new_id(&mut next);
    let decode_vector_block = new_id(&mut next);
    let decode_vector_in_block = new_id(&mut next);
    let decode_vector_label = new_id(&mut next);
    functions.extend(inst(
        54,
        &[v2f16_ty, decode_vector_fn, 0, decode_vector_fn_ty],
    ));
    functions.extend(inst(55, &[psb_arr_ptr_ty, decode_vector_ptr]));
    functions.extend(inst(55, &[arr2_ty, decode_vector_block]));
    functions.extend(inst(55, &[arr2_ty, decode_vector_in_block]));
    functions.extend(inst(248, &[decode_vector_label]));
    functions.extend(inst(254, &[v2_f16_one]));
    functions.extend(inst(56, &[]));

    functions.extend(inst(54, &[void_ty, main_id, 0, main_fn_ty]));
    let main_label = new_id(&mut next);
    functions.extend(inst(248, &[main_label]));
    let ptr_a = new_id(&mut next);
    functions.extend(inst(65, &[f16_ptr_ty, ptr_a, ssbo_id, u32_zero, u32_zero]));
    let ptr_b = new_id(&mut next);
    functions.extend(inst(
        65,
        &[f16_ptr_ty, ptr_b, ssbo_id, u32_zero, u32_offset_b],
    ));
    let ptr_c = new_id(&mut next);
    functions.extend(inst(
        65,
        &[f16_ptr_ty, ptr_c, ssbo_id, u32_zero, u32_offset_c],
    ));
    let ptr_decoded = new_id(&mut next);
    functions.extend(inst(
        65,
        &[
            f16_ptr_ty,
            ptr_decoded,
            ssbo_id,
            u32_zero,
            u32_offset_decoded,
        ],
    ));
    let ptr_coord = new_id(&mut next);
    functions.extend(inst(
        65,
        &[f16_ptr_ty, ptr_coord, ssbo_id, u32_zero, u32_offset_coord],
    ));
    let ptr_coord_y = new_id(&mut next);
    functions.extend(inst(
        65,
        &[
            f16_ptr_ty,
            ptr_coord_y,
            ssbo_id,
            u32_zero,
            u32_offset_coord_y,
        ],
    ));
    let ptr_length = new_id(&mut next);
    functions.extend(inst(
        65,
        &[f16_ptr_ty, ptr_length, ssbo_id, u32_zero, u32_offset_length],
    ));
    let a_value = new_id(&mut next);
    functions.extend(inst(4457, &[mat_a_ty, a_value, ptr_a, u32_zero, u32_depth]));
    let b_value = new_id(&mut next);
    functions.extend(inst(
        4457,
        &[mat_b_ty, b_value, ptr_b, u32_zero, u32_columns],
    ));
    let c_init = new_id(&mut next);
    functions.extend(inst(80, &[mat_acc_ty, c_init, f16_zero]));
    let c_sum = new_id(&mut next);
    functions.extend(inst(4459, &[mat_acc_ty, c_sum, a_value, b_value, c_init]));
    let c_plus = new_id(&mut next);
    functions.extend(inst(5369, &[mat_acc_ty, c_plus, c_sum, add_fn]));
    let c_reduced = new_id(&mut next);
    functions.extend(inst(5366, &[mat_acc_ty, c_reduced, c_plus, 1, combine_fn]));
    let length_value = new_id(&mut next);
    functions.extend(inst(4460, &[u32_ty, length_value, mat_acc_ty]));
    let coord = new_id(&mut next);
    functions.extend(inst(5363, &[uvec2_ty, coord, c_plus, u32_zero]));
    let coord_x = new_id(&mut next);
    functions.extend(inst(81, &[u32_ty, coord_x, coord, 0]));
    let coord_y = new_id(&mut next);
    functions.extend(inst(81, &[u32_ty, coord_y, coord, 1]));
    let coord_x_f16 = new_id(&mut next);
    functions.extend(inst(112, &[f16_ty, coord_x_f16, coord_x]));
    functions.extend(inst(62, &[ptr_coord, coord_x_f16]));
    let coord_y_f16 = new_id(&mut next);
    functions.extend(inst(112, &[f16_ty, coord_y_f16, coord_y]));
    functions.extend(inst(62, &[ptr_coord_y, coord_y_f16]));
    let length_f16 = new_id(&mut next);
    functions.extend(inst(112, &[f16_ty, length_f16, length_value]));
    functions.extend(inst(62, &[ptr_length, length_f16]));
    functions.extend(inst(4458, &[ptr_c, c_reduced, u32_zero, u32_columns]));
    let layout_initial = new_id(&mut next);
    functions.extend(inst(5372, &[layout_ty, layout_initial]));
    let layout_block = new_id(&mut next);
    functions.extend(inst(
        5384,
        &[layout_ty, layout_block, layout_initial, u32_one, u32_two],
    ));
    let layout = new_id(&mut next);
    functions.extend(inst(
        5373,
        &[layout_ty, layout, layout_block, u32_rows, u32_depth],
    ));
    let array_ptr = new_id(&mut next);
    functions.extend(inst(65, &[arr_ptr_ty, array_ptr, ssbo_id, u32_zero]));
    let undef_matrix = new_id(&mut next);
    functions.extend(inst(1, &[mat_a_ty, undef_matrix]));
    let decoded = new_id(&mut next);
    functions.extend(inst(
        5367,
        &[
            mat_a_ty,
            decoded,
            array_ptr,
            undef_matrix,
            layout,
            0,
            6,
            decode_scalar_fn,
            decode_vector_fn,
        ],
    ));
    functions.extend(inst(4458, &[ptr_decoded, decoded, u32_zero, u32_depth]));
    functions.extend(inst(253, &[]));
    functions.extend(inst(56, &[]));

    let mut words = HEADER.to_vec();
    for capability in [
        1u32, 9, 4433, 5345, 5347, 6022, 5429, 5430, 5432, 5438, 5433, 5434, 5439, 5447,
    ] {
        words.extend(inst(17, &[capability]));
    }
    for name in [
        "SPV_KHR_cooperative_matrix",
        "SPV_EXT_cooperative_matrix_maintenance1",
        "SPV_NV_cooperative_matrix2",
        "SPV_NV_tensor_addressing",
        "SPV_NV_cooperative_matrix_decode_vector",
        "SPV_KHR_physical_storage_buffer",
        "SPV_KHR_storage_buffer_storage_class",
        "SPV_KHR_vulkan_memory_model",
    ] {
        let operands = pack_name(name);
        words.extend(inst(10, &operands));
    }
    words.extend(inst(14, &[0, 3]));
    let mut entry = vec![5u32, main_id];
    entry.extend(pack_name("main"));
    entry.push(ssbo_id);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[main_id, 17, subgroup_size, 1, 1]));
    words.extend(inst(71, &[ssbo_id, 34, 0]));
    words.extend(inst(71, &[ssbo_id, 33, 0]));
    words.extend(inst(71, &[arr_ty, 6, 2]));
    words.extend(inst(71, &[struct_ty, 2]));
    words.extend(inst(72, &[struct_ty, 0, 35, 0]));
    words.extend(types);
    words.extend(functions);
    words[3] = next;
    words
}

pub fn spirv_cooperative_layouts() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [1u32, 4201, 5345, 6022] {
        words.extend(inst(17, &[capability]));
    }
    for name in [
        "SPV_KHR_cooperative_matrix",
        "SPV_ARM_cooperative_matrix_layouts",
    ] {
        let operands = pack_name(name);
        words.extend(inst(10, &operands));
    }
    words.extend(inst(14, &[0, 3]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(19, &[2]));
    words.extend(inst(33, &[3, 2]));
    words.extend(inst(54, &[2, 1, 0, 3]));
    words.extend(inst(248, &[4]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

pub fn spirv_untyped_pointers() -> Vec<u32> {
    let mut words = vec![0x0723_0203, 0x0001_0600, 0, 14, 0];
    let extension = pack_name("SPV_KHR_untyped_pointers");
    words.extend(inst(17, &[1]));
    words.extend(inst(17, &[4473]));
    words.extend(inst(10, &extension));
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.push(7);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[4, 2]));
    words.extend(inst(72, &[4, 0, 35, 0]));
    words.extend(inst(71, &[7, 34, 0]));
    words.extend(inst(71, &[7, 33, 0]));
    words.extend(inst(19, &[2]));
    words.extend(inst(21, &[3, 32, 0]));
    words.extend(inst(30, &[4, 3]));
    words.extend(inst(43, &[3, 5, 0]));
    words.extend(inst(43, &[3, 8, 7]));
    words.extend(inst(4417, &[6, 12]));
    words.extend(inst(4418, &[6, 7, 12, 4]));
    words.extend(inst(33, &[9, 2]));
    words.extend(inst(54, &[2, 1, 0, 9]));
    words.extend(inst(248, &[11]));
    words.extend(inst(4419, &[6, 10, 4, 7, 5]));
    words.extend(inst(61, &[3, 12, 10]));
    words.extend(inst(128, &[3, 13, 12, 8]));
    words.extend(inst(62, &[10, 13]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

pub fn spirv_long_vector() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(17, &[1]));
    words.extend(inst(17, &[5425]));
    words.extend(inst(10, &pack_name("SPV_EXT_long_vector")));
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.push(2);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[8, 2]));
    words.extend(inst(72, &[8, 0, 35, 0]));
    words.extend(inst(71, &[2, 34, 0]));
    words.extend(inst(71, &[2, 33, 0]));
    words.extend(inst(19, &[3]));
    words.extend(inst(33, &[4, 3]));
    words.extend(inst(21, &[5, 32, 0]));
    words.extend(inst(22, &[6, 32]));
    words.extend(inst(23, &[7, 6, 8]));
    words.extend(inst(30, &[8, 5]));
    words.extend(inst(32, &[9, 12, 8]));
    words.extend(inst(32, &[10, 12, 5]));
    words.extend(inst(59, &[9, 2, 12]));
    words.extend(inst(43, &[5, 11, 0]));
    for (id, value) in [
        (12u32, 0x3f80_0000u32),
        (13, 0x4000_0000),
        (14, 0x4040_0000),
        (15, 0x4080_0000),
        (16, 0x40a0_0000),
        (17, 0x40c0_0000),
        (18, 0x40e0_0000),
        (19, 0x4100_0000),
    ] {
        words.extend(inst(43, &[6, id, value]));
    }
    words.extend(inst(44, &[7, 20, 12, 13, 14, 15, 16, 17, 18, 19]));
    words.extend(inst(54, &[3, 1, 0, 4]));
    words.extend(inst(248, &[21]));
    words.extend(inst(81, &[6, 22, 20, 6]));
    words.extend(inst(109, &[5, 23, 22]));
    words.extend(inst(65, &[10, 24, 2, 11]));
    words.extend(inst(62, &[24, 23]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

pub fn spirv_subgroup_partitioned() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [1u32, 5297] {
        words.extend(inst(17, &[capability]));
    }
    words.extend(inst(10, &pack_name("SPV_EXT_shader_subgroup_partitioned")));
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.push(2);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[8, 2]));
    words.extend(inst(72, &[8, 0, 35, 0]));
    words.extend(inst(71, &[2, 34, 0]));
    words.extend(inst(71, &[2, 33, 0]));
    words.extend(inst(19, &[3]));
    words.extend(inst(33, &[4, 3]));
    words.extend(inst(21, &[5, 32, 0]));
    words.extend(inst(23, &[6, 5, 4]));
    words.extend(inst(30, &[8, 5]));
    words.extend(inst(32, &[9, 12, 8]));
    words.extend(inst(32, &[10, 12, 5]));
    words.extend(inst(59, &[9, 2, 12]));
    words.extend(inst(43, &[5, 11, 1]));
    words.extend(inst(43, &[5, 12, 0]));
    words.extend(inst(54, &[3, 1, 0, 4]));
    words.extend(inst(248, &[20]));
    words.extend(inst(5296, &[6, 21, 11]));
    words.extend(inst(81, &[5, 22, 21, 0]));
    words.extend(inst(65, &[10, 23, 2, 12]));
    words.extend(inst(62, &[23, 22]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

pub fn spirv_push_bank() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(17, &[1]));
    words.extend(inst(17, &[5423]));
    words.extend(inst(10, &pack_name("SPV_NV_push_constant_bank")));
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[2, 12]);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[6, 2]));
    words.extend(inst(72, &[6, 0, 35, 0]));
    words.extend(inst(72, &[6, 1, 35, 4]));
    words.extend(inst(71, &[12, 5397, 1]));
    words.extend(inst(71, &[9, 2]));
    words.extend(inst(72, &[9, 0, 35, 0]));
    words.extend(inst(71, &[2, 34, 0]));
    words.extend(inst(71, &[2, 33, 0]));
    words.extend(inst(19, &[3]));
    words.extend(inst(33, &[4, 3]));
    words.extend(inst(21, &[5, 32, 0]));
    words.extend(inst(30, &[6, 5, 5]));
    words.extend(inst(32, &[7, 9, 6]));
    words.extend(inst(32, &[8, 9, 5]));
    words.extend(inst(30, &[9, 5]));
    words.extend(inst(32, &[10, 12, 9]));
    words.extend(inst(32, &[11, 12, 5]));
    words.extend(inst(59, &[10, 2, 12]));
    words.extend(inst(59, &[7, 12, 9]));
    words.extend(inst(43, &[5, 13, 0]));
    words.extend(inst(43, &[5, 14, 1]));
    words.extend(inst(54, &[3, 1, 0, 4]));
    words.extend(inst(248, &[20]));
    words.extend(inst(65, &[8, 21, 12, 13]));
    words.extend(inst(61, &[5, 22, 21]));
    words.extend(inst(65, &[8, 23, 12, 14]));
    words.extend(inst(61, &[5, 24, 23]));
    words.extend(inst(128, &[5, 25, 22, 24]));
    words.extend(inst(65, &[11, 26, 2, 13]));
    words.extend(inst(62, &[26, 25]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

pub fn spirv_push_bank_fragment() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(17, &[1]));
    words.extend(inst(17, &[5423]));
    words.extend(inst(10, &pack_name("SPV_NV_push_constant_bank")));
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![4u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[2, 12]);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 7]));
    words.extend(inst(71, &[7, 2]));
    words.extend(inst(72, &[7, 0, 35, 0]));
    words.extend(inst(71, &[12, 5397, 1]));
    words.extend(inst(71, &[2, 30, 0]));
    words.extend(inst(19, &[3]));
    words.extend(inst(33, &[4, 3]));
    words.extend(inst(22, &[5, 32]));
    words.extend(inst(23, &[6, 5, 4]));
    words.extend(inst(30, &[7, 6]));
    words.extend(inst(32, &[8, 9, 7]));
    words.extend(inst(32, &[9, 9, 6]));
    words.extend(inst(21, &[10, 32, 0]));
    words.extend(inst(32, &[11, 3, 6]));
    words.extend(inst(59, &[11, 2, 3]));
    words.extend(inst(59, &[8, 12, 9]));
    words.extend(inst(43, &[10, 13, 0]));
    words.extend(inst(54, &[3, 1, 0, 4]));
    words.extend(inst(248, &[14]));
    words.extend(inst(65, &[9, 15, 12, 13]));
    words.extend(inst(61, &[6, 16, 15]));
    words.extend(inst(62, &[2, 16]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

pub fn spirv_early_late(ext: bool) -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(17, &[1]));
    if ext {
        words.extend(inst(17, &[5453]));
        words.extend(inst(
            10,
            &pack_name("SPV_EXT_shader_early_and_late_fragment_tests"),
        ));
    } else {
        words.extend(inst(
            10,
            &pack_name("SPV_AMD_shader_early_and_late_fragment_tests"),
        ));
    }
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![4u32, 1];
    entry.extend(pack_name("main"));
    entry.push(2);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 7]));
    words.extend(inst(16, &[1, if ext { 5452 } else { 5017 }]));
    words.extend(inst(71, &[2, 30, 0]));
    words.extend(inst(19, &[3]));
    words.extend(inst(33, &[4, 3]));
    words.extend(inst(22, &[5, 32]));
    words.extend(inst(23, &[6, 5, 4]));
    words.extend(inst(32, &[7, 3, 6]));
    words.extend(inst(59, &[7, 2, 3]));
    words.extend(inst(43, &[5, 8, 0x3e80_0000]));
    words.extend(inst(43, &[5, 9, 0x3f00_0000]));
    words.extend(inst(43, &[5, 10, 0x3f40_0000]));
    words.extend(inst(43, &[5, 11, 0x3f80_0000]));
    words.extend(inst(44, &[6, 12, 8, 9, 10, 11]));
    words.extend(inst(54, &[3, 1, 0, 4]));
    words.extend(inst(248, &[13]));
    words.extend(inst(62, &[2, 12]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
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
        (36, 9),
        (37, 10),
        (38, 11),
        (39, 12),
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
    words.extend(inst(4195, &[13, 90, 79, 22]));
    words.extend(inst(115, &[6, 91, 90]));
    words.extend(inst(124, &[4, 92, 91]));
    words.extend(inst(65, &[19, 93, 30, 20, 36]));
    words.extend(inst(62, &[93, 92]));
    words.extend(inst(4195, &[11, 95, 79, 35]));
    words.extend(inst(115, &[6, 96, 95]));
    words.extend(inst(124, &[4, 97, 96]));
    words.extend(inst(65, &[19, 98, 30, 20, 37]));
    words.extend(inst(62, &[98, 97]));
    words.extend(inst(4195, &[12, 100, 79, 39]));
    words.extend(inst(115, &[6, 101, 100]));
    words.extend(inst(124, &[4, 102, 101]));
    words.extend(inst(65, &[19, 103, 30, 20, 38]));
    words.extend(inst(62, &[103, 102]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}
