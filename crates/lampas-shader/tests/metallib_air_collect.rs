macro_rules! md_node {
    ($module:ident, $($operand:expr),* $(,)?) => {{
        let operands = vec![$($operand),*];
        $module.metadata.node(operands)
    }};
}

use lampas_shader::interface::{MeshBuiltIn, ScalarKind as InterfaceScalarKind, ScalarType};
use lampas_shader::meshout::LeafKind;
use lampas_shader::message::MessageArgument;
use lampas_shader::metallib::air;
use lampas_shader::metallib::air::ir::*;
use lampas_shader::metallib::container::{Library, replace_bitcode};
use lampas_shader::metallib::fixture::{FixtureFunctionBitcode, library_with_bitcode};
use lampas_shader::msltess::TessInstrumentSpec;
use lampas_shader::reflect::ShaderStage;
use lampas_shader::trace::ScalarKind;
use lampas_shader::trace::TraceStage;

fn add_type(module: &mut Module, ty: Type) -> u32 {
    module.ensure_type(ty)
}

fn add_global_function(
    module: &mut Module,
    name: &str,
    result: u32,
    params: Vec<u32>,
    vararg: bool,
) -> (u32, u32) {
    let fn_ty = add_type(
        module,
        Type::Function {
            vararg,
            result,
            params,
        },
    );
    let ptr_ty = add_type(
        module,
        Type::TypedPointer {
            pointee: fn_ty,
            address_space: 0,
        },
    );
    let slot = module.globals.len() as u32;
    module.globals.push(GlobalValue {
        kind: GlobalKind::Function,
        name: name.to_owned(),
        type_id: fn_ty,
        constant: false,
        initializer: None,
        linkage: 0,
        visibility: 0,
        unnamed_addr: 0,
        thread_local: 0,
        alignment: 0,
        section: None,
        dll_storage: 0,
        comdat: None,
        attributes: 0,
        dso_local: 0,
        is_proto: true,
        calling_convention: 0,
        aliasee: 0,
        address_space: 0,
        metadata: Vec::new(),
    });
    module.value_kinds.push(ValueKind::Global(slot as usize));
    module.value_types.push(ptr_ty);
    (slot, fn_ty)
}

fn add_constant(module: &mut Module, ty: u32, constant: Constant) -> u32 {
    let id = (module.globals.len() + module.constants.len()) as u32;
    module.constants.push(ConstantEntry {
        ty,
        constant: constant.clone(),
    });
    module.value_kinds.push(ValueKind::Constant(constant));
    module.value_types.push(ty);
    id
}

fn i32_const(module: &mut Module, i32_ty: u32, value: i64) -> u32 {
    if let Some(index) = module.constants.iter().position(|entry| {
        entry.ty == i32_ty && entry.constant == Constant::Integer { value, width: 32 }
    }) {
        return (module.globals.len() + index) as u32;
    }
    add_constant(module, i32_ty, Constant::Integer { value, width: 32 })
}

fn metadata_int(module: &mut Module, i32_ty: u32, value: i64) -> MdRef {
    let id = i32_const(module, i32_ty, value);
    module.i32_metadata(id)
}

fn add_string_global(module: &mut Module, name: &str, bytes: &[u8], i8_ty: u32) -> u32 {
    let array_ty = add_type(
        module,
        Type::Array {
            count: bytes.len() as u64,
            element: i8_ty,
        },
    );
    let ptr_ty = add_type(
        module,
        Type::TypedPointer {
            pointee: array_ty,
            address_space: 2,
        },
    );
    let global_index = module.globals.len() as u32;
    module.globals.push(GlobalValue {
        kind: GlobalKind::Variable,
        name: name.to_owned(),
        type_id: array_ty,
        constant: true,
        initializer: None,
        linkage: 0,
        visibility: 0,
        unnamed_addr: 0,
        thread_local: 0,
        alignment: 1,
        section: None,
        dll_storage: 0,
        comdat: None,
        attributes: 0,
        dso_local: 0,
        is_proto: false,
        calling_convention: 0,
        aliasee: 0,
        address_space: 2,
        metadata: Vec::new(),
    });
    module
        .value_kinds
        .push(ValueKind::Global(global_index as usize));
    module.value_types.push(ptr_ty);
    let const_id = add_constant(
        module,
        array_ty,
        Constant::ZeroString {
            bytes: bytes.to_vec(),
            nul: true,
        },
    );
    module.globals[global_index as usize].initializer = Some(u64::from(const_id));
    global_index
}

fn fn_ptr_type(module: &mut Module, fn_ty: u32) -> u32 {
    add_type(
        module,
        Type::TypedPointer {
            pointee: fn_ty,
            address_space: 0,
        },
    )
}

fn make_function_value(module: &mut Module, fn_ty: u32, slot: u32) -> MdRef {
    let ptr_ty = fn_ptr_type(module, fn_ty);
    MdRef::Item(module.metadata.value(ptr_ty, slot))
}

fn entry_node(module: &mut Module, function: MdRef, outputs: u32, inputs: u32) -> u32 {
    md_node!(module, function, MdRef::Item(outputs), MdRef::Item(inputs),)
}

fn build_message_module() -> Vec<u8> {
    let mut module = Module {
        triple: "air64_v27-apple-macosx15.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = add_type(&mut module, Type::Void);
    let i8_ty = add_type(&mut module, Type::Integer(8));
    let i32_ty = add_type(&mut module, Type::Integer(32));
    let i64_ty = add_type(&mut module, Type::Integer(64));
    let ptr2_i8 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i8_ty,
            address_space: 2,
        },
    );
    let ptr0_i8 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i8_ty,
            address_space: 0,
        },
    );
    let uint3 = add_type(
        &mut module,
        Type::Vector {
            count: 3,
            element: i32_ty,
            scalable: false,
        },
    );
    let (wrapper_slot, wrapper_ty) = add_global_function(
        &mut module,
        "_log",
        void_ty,
        vec![ptr2_i8, ptr2_i8, i64_ty],
        true,
    );
    let (os_log_slot, os_log_ty) = add_global_function(
        &mut module,
        "air.os_log",
        void_ty,
        vec![ptr2_i8, ptr2_i8, i32_ty, ptr2_i8, ptr0_i8, i64_ty],
        false,
    );
    let (main_slot, main_ty) =
        add_global_function(&mut module, "main", void_ty, vec![uint3], false);
    let format_global = add_string_global(&mut module, ".str", b"value=%d\n\0", i8_ty);
    let null_ptr = add_constant(&mut module, ptr0_i8, Constant::Null);
    let null_ptr2 = add_constant(&mut module, ptr2_i8, Constant::Null);
    let i32_zero = i32_const(&mut module, i32_ty, 0);
    let i64_size = add_constant(
        &mut module,
        i64_ty,
        Constant::Integer {
            value: 4,
            width: 32,
        },
    );
    let index_zero = i32_const(&mut module, i32_ty, 0);
    let format_id = module
        .value_kinds
        .iter()
        .position(|kind| matches!(kind, ValueKind::Global(g) if *g == format_global as usize))
        .unwrap() as u32;
    let module_count = module.module_value_count();
    // wrapper body: call air.os_log(null, null, 0, format_param, null, size_param)
    let wrapper_body = FunctionBody {
        slot: wrapper_slot,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![ValueKind::Argument; 3],
        local_types: vec![ptr2_i8, ptr2_i8, i64_ty],
        instructions: vec![
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: os_log_ty,
                callee: os_log_slot,
                args: vec![
                    null_ptr2,
                    null_ptr2,
                    i32_zero,
                    module_count + 1,
                    null_ptr,
                    module_count + 2,
                ],
                varargs: Vec::new(),
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    // main: extract grid.x, call wrapper(logger, format, size, grid.x)
    let extracted = module_count + 1;
    let main_body = FunctionBody {
        slot: main_slot,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![ValueKind::Argument, ValueKind::Instruction],
        local_types: vec![uint3, i32_ty],
        instructions: vec![
            Instruction::ExtractElement {
                vector: module_count,
                index: index_zero,
                result_ty: i32_ty,
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: wrapper_ty,
                callee: wrapper_slot,
                args: vec![null_ptr2, format_id, i64_size],
                varargs: vec![extracted],
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![Some(extracted), None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    module.functions.push(wrapper_body);
    module.functions.push(main_body);
    module.globals[wrapper_slot as usize].is_proto = false;
    module.globals[main_slot as usize].is_proto = false;

    let inputs = md_node!(module, {
        let arg0 = vec![
            metadata_int(&mut module, i32_ty, 0),
            module.metadata_string("air.thread_position_in_grid"),
            module.metadata_string("air.arg_type_name"),
            module.metadata_string("uint3"),
            module.metadata_string("air.arg_name"),
            module.metadata_string("gid"),
        ];
        MdRef::Item(module.metadata.node(arg0))
    });
    let outputs = module.metadata.node(Vec::new());
    let function = make_function_value(&mut module, main_ty, main_slot);
    let entry = entry_node(&mut module, function, outputs, inputs);
    module
        .metadata
        .named
        .push(("air.kernel".to_owned(), vec![MdRef::Item(entry)]));
    air::encode(&module).unwrap()
}

#[test]
fn air_message_instrumentation_captures_os_log_wrapper_calls() {
    let bitcode = build_message_module();
    let instrumented =
        air::message::instrument_messages(&bitcode, "main", TraceStage::Compute, 3, 8, &[0])
            .expect("instrument messages");
    assert_eq!(instrumented.sites.len(), 1);
    assert_eq!(instrumented.sites[0].site, 3);
    assert_eq!(instrumented.sites[0].format, "value=%d\n");
    assert_eq!(instrumented.buffer_index, 1);
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let interface = air::interface::parse(&decoded);
    let entry = interface.by_name("main").expect("entry");
    assert_eq!(entry.arguments.len(), 2);
    assert_eq!(entry.arguments[1].kind, "air.buffer");
    assert_eq!(entry.arguments[1].location_index, Some(1));
    let body = decoded.function_body(entry.global_index as usize).unwrap();
    assert!(body.instructions.iter().any(|instruction| {
        matches!(instruction, Instruction::Call { callee, .. } if decoded.global(*callee).is_some_and(|global| global.name == "air.atomic.global.add.u.i32"))
    }));
    let reencoded = air::encode(&decoded).unwrap();
    air::decode(&reencoded).unwrap();
}

fn build_materialized_message_module() -> Vec<u8> {
    let mut module = Module {
        triple: "air64_v27-apple-macosx15.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = add_type(&mut module, Type::Void);
    let i8_ty = add_type(&mut module, Type::Integer(8));
    let i32_ty = add_type(&mut module, Type::Integer(32));
    let i64_ty = add_type(&mut module, Type::Integer(64));
    let f32_ty = add_type(&mut module, Type::Float);
    let ptr2_i8 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i8_ty,
            address_space: 2,
        },
    );
    let ptr0_i8 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i8_ty,
            address_space: 0,
        },
    );
    let args_struct = add_type(
        &mut module,
        Type::Struct {
            name: "Args".to_owned(),
            packed: false,
            elements: vec![i32_ty, f32_ty],
            opaque: false,
        },
    );
    let ptr0_args = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: args_struct,
            address_space: 0,
        },
    );
    let ptr0_i32 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i32_ty,
            address_space: 0,
        },
    );
    let ptr0_f32 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: f32_ty,
            address_space: 0,
        },
    );
    let (os_log_slot, os_log_ty) = add_global_function(
        &mut module,
        "air.os_log",
        void_ty,
        vec![ptr2_i8, ptr2_i8, i32_ty, ptr2_i8, ptr0_i8, i64_ty],
        false,
    );
    let (main_slot, main_ty) = add_global_function(&mut module, "main", void_ty, vec![], false);
    let format_global = add_string_global(&mut module, ".str", b"value=%d f=%.2f\n\0", i8_ty);
    let null_ptr2 = add_constant(&mut module, ptr2_i8, Constant::Null);
    let zero = i32_const(&mut module, i32_ty, 0);
    let one = i32_const(&mut module, i32_ty, 1);
    let seven = add_constant(
        &mut module,
        i32_ty,
        Constant::Integer {
            value: 7,
            width: 32,
        },
    );
    let float_bits = 1.5f32.to_bits();
    let half = add_constant(
        &mut module,
        f32_ty,
        Constant::Float {
            bits: u64::from(float_bits),
            width: 32,
        },
    );
    let arg_size = add_constant(
        &mut module,
        i64_ty,
        Constant::Integer {
            value: 8,
            width: 64,
        },
    );
    let format_id = module
        .value_kinds
        .iter()
        .position(|kind| matches!(kind, ValueKind::Global(g) if *g == format_global as usize))
        .unwrap() as u32;
    let module_count = module.module_value_count();
    let alloca_result = module_count;
    let field_zero = module_count + 1;
    let field_one = module_count + 2;
    let args_pointer = module_count + 3;
    let main_body = FunctionBody {
        slot: main_slot,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![
            ValueKind::Instruction,
            ValueKind::Instruction,
            ValueKind::Instruction,
            ValueKind::Instruction,
        ],
        local_types: vec![ptr0_args, ptr0_i32, ptr0_f32, ptr0_i8],
        instructions: vec![
            Instruction::Alloca {
                ty: args_struct,
                size_ty: i32_ty,
                size: 1,
                alignment: 8,
                in_alloca: false,
                swift_error: false,
                address_space: 0,
                result_ty: ptr0_args,
            },
            Instruction::Gep {
                flags: 1,
                pointee_ty: args_struct,
                result_type: ptr0_i32,
                operands: vec![alloca_result, zero, zero],
            },
            Instruction::Gep {
                flags: 1,
                pointee_ty: args_struct,
                result_type: ptr0_f32,
                operands: vec![alloca_result, zero, one],
            },
            Instruction::Store {
                value: seven,
                pointer: field_zero,
                alignment: 4,
                volatile: false,
                ordering: 0,
                syncscope: 0,
            },
            Instruction::Store {
                value: half,
                pointer: field_one,
                alignment: 4,
                volatile: false,
                ordering: 0,
                syncscope: 0,
            },
            Instruction::Cast {
                opcode: 11,
                flags: 0,
                source_ty: ptr0_args,
                operand: alloca_result,
                result_ty: ptr0_i8,
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: os_log_ty,
                callee: os_log_slot,
                args: vec![
                    null_ptr2,
                    null_ptr2,
                    zero,
                    format_id,
                    args_pointer,
                    arg_size,
                ],
                varargs: Vec::new(),
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![
            Some(alloca_result),
            Some(field_zero),
            Some(field_one),
            None,
            None,
            Some(args_pointer),
            None,
            None,
        ],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    module.functions.push(main_body);
    module.globals[main_slot as usize].is_proto = false;
    let outputs = module.metadata.node(Vec::new());
    let inputs = module.metadata.node(Vec::new());
    let function = make_function_value(&mut module, main_ty, main_slot);
    let entry = entry_node(&mut module, function, outputs, inputs);
    module
        .metadata
        .named
        .push(("air.kernel".to_owned(), vec![MdRef::Item(entry)]));
    air::encode(&module).unwrap()
}

#[test]
fn air_message_instrumentation_decodes_materialized_os_log_arguments() {
    let bitcode = build_materialized_message_module();
    let instrumented =
        air::message::instrument_messages(&bitcode, "main", TraceStage::Compute, 0, 8, &[])
            .expect("instrument materialized os_log");
    assert_eq!(instrumented.sites.len(), 1);
    assert_eq!(instrumented.sites[0].format, "value=%d f=%.2f\n");
    assert_eq!(
        instrumented.sites[0].arguments,
        vec![
            MessageArgument {
                kind: ScalarKind::Int32,
                components: 1,
            },
            MessageArgument {
                kind: ScalarKind::Float32,
                components: 1,
            },
        ]
    );
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let reencoded = air::encode(&decoded).expect("reencode instrumented");
    air::decode(&reencoded).expect("decode reencoded");
}

fn build_literal_wrapper_message_module() -> Vec<u8> {
    let mut module = Module {
        triple: "air64_v27-apple-macosx15.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = add_type(&mut module, Type::Void);
    let i8_ty = add_type(&mut module, Type::Integer(8));
    let i32_ty = add_type(&mut module, Type::Integer(32));
    let i64_ty = add_type(&mut module, Type::Integer(64));
    let ptr2_i8 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i8_ty,
            address_space: 2,
        },
    );
    let ptr0_i8 = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i8_ty,
            address_space: 0,
        },
    );
    let (os_log_slot, os_log_ty) = add_global_function(
        &mut module,
        "air.os_log",
        void_ty,
        vec![ptr2_i8, ptr2_i8, i32_ty, ptr2_i8, ptr0_i8, i64_ty],
        false,
    );
    let (wrapper_slot, wrapper_ty) = add_global_function(
        &mut module,
        "_log_literal",
        void_ty,
        vec![ptr2_i8, i64_ty],
        true,
    );
    let (main_slot, main_ty) = add_global_function(&mut module, "main", void_ty, vec![], false);
    let format_global = add_string_global(&mut module, ".str", b"value=%d\n\0", i8_ty);
    let null_ptr2 = add_constant(&mut module, ptr2_i8, Constant::Null);
    let null_ptr = add_constant(&mut module, ptr0_i8, Constant::Null);
    let zero = i32_const(&mut module, i32_ty, 0);
    let forty_two = add_constant(
        &mut module,
        i32_ty,
        Constant::Integer {
            value: 42,
            width: 32,
        },
    );
    let arg_size = add_constant(
        &mut module,
        i64_ty,
        Constant::Integer {
            value: 4,
            width: 64,
        },
    );
    let format_id = module
        .value_kinds
        .iter()
        .position(|kind| matches!(kind, ValueKind::Global(g) if *g == format_global as usize))
        .unwrap() as u32;
    let module_count = module.module_value_count();
    let wrapper_body = FunctionBody {
        slot: wrapper_slot,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![ValueKind::Argument, ValueKind::Argument],
        local_types: vec![ptr2_i8, i64_ty],
        instructions: vec![
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: os_log_ty,
                callee: os_log_slot,
                args: vec![
                    null_ptr2,
                    null_ptr2,
                    zero,
                    format_id,
                    null_ptr,
                    module_count + 1,
                ],
                varargs: Vec::new(),
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    let main_body = FunctionBody {
        slot: main_slot,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: Vec::new(),
        local_types: Vec::new(),
        instructions: vec![
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: wrapper_ty,
                callee: wrapper_slot,
                args: vec![null_ptr2, arg_size],
                varargs: vec![forty_two],
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    module.functions.push(wrapper_body);
    module.functions.push(main_body);
    module.globals[wrapper_slot as usize].is_proto = false;
    module.globals[main_slot as usize].is_proto = false;
    let outputs = module.metadata.node(Vec::new());
    let inputs = module.metadata.node(Vec::new());
    let function = make_function_value(&mut module, main_ty, main_slot);
    let entry = entry_node(&mut module, function, outputs, inputs);
    module
        .metadata
        .named
        .push(("air.kernel".to_owned(), vec![MdRef::Item(entry)]));
    air::encode(&module).unwrap()
}

#[test]
fn air_message_instrumentation_decodes_constant_format_os_log_wrappers() {
    let bitcode = build_literal_wrapper_message_module();
    let instrumented =
        air::message::instrument_messages(&bitcode, "main", TraceStage::Compute, 0, 8, &[])
            .expect("instrument literal os_log wrapper");
    assert_eq!(instrumented.sites.len(), 1);
    assert_eq!(instrumented.sites[0].format, "value=%d\n");
    assert_eq!(
        instrumented.sites[0].arguments,
        vec![MessageArgument {
            kind: ScalarKind::Int32,
            components: 1,
        }]
    );
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    air::encode(&decoded).expect("reencode instrumented");
}

fn build_mesh_module() -> Vec<u8> {
    let mut module = Module {
        triple: "air64_v27-apple-macosx15.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = add_type(&mut module, Type::Void);
    let i8_ty = add_type(&mut module, Type::Integer(8));
    let i32_ty = add_type(&mut module, Type::Integer(32));
    let f32_ty = add_type(&mut module, Type::Float);
    let vec4_ty = add_type(
        &mut module,
        Type::Vector {
            count: 4,
            element: f32_ty,
            scalable: false,
        },
    );
    let vec3_ty = add_type(
        &mut module,
        Type::Vector {
            count: 3,
            element: i32_ty,
            scalable: false,
        },
    );
    let mesh_ty = add_type(
        &mut module,
        Type::Struct {
            name: "_mesh_t".to_owned(),
            packed: false,
            elements: Vec::new(),
            opaque: true,
        },
    );
    let ptr7_mesh = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: mesh_ty,
            address_space: 7,
        },
    );
    let (pos_fn, pos_ty) = add_global_function(
        &mut module,
        "air.set_position_mesh",
        void_ty,
        vec![ptr7_mesh, i32_ty, vec4_ty],
        false,
    );
    let (vdata_fn, vdata_ty) = add_global_function(
        &mut module,
        "air.set_vertex_data_mesh.v4f32",
        void_ty,
        vec![ptr7_mesh, i32_ty, i32_ty, vec4_ty],
        false,
    );
    let (clip_fn, clip_ty) = add_global_function(
        &mut module,
        "air.set_clip_distance_mesh",
        void_ty,
        vec![ptr7_mesh, i32_ty, i32_ty, f32_ty],
        false,
    );
    let (pid_fn, pid_ty) = add_global_function(
        &mut module,
        "air.set_primitive_id_mesh",
        void_ty,
        vec![ptr7_mesh, i32_ty, i32_ty],
        false,
    );
    let (pdata_fn, pdata_ty) = add_global_function(
        &mut module,
        "air.set_primitive_data_mesh.v4f32",
        void_ty,
        vec![ptr7_mesh, i32_ty, i32_ty, vec4_ty],
        false,
    );
    let (index_fn, index_ty) = add_global_function(
        &mut module,
        "air.set_index_mesh",
        void_ty,
        vec![ptr7_mesh, i32_ty, i8_ty],
        false,
    );
    let (count_fn, count_ty) = add_global_function(
        &mut module,
        "air.set_primitive_count_mesh",
        void_ty,
        vec![ptr7_mesh, i32_ty],
        false,
    );
    let (mesh_slot, mesh_fn_ty) = add_global_function(
        &mut module,
        "mesh_main",
        void_ty,
        vec![ptr7_mesh, i32_ty],
        false,
    );
    let zero = i32_const(&mut module, i32_ty, 0);
    let _ = i32_const(&mut module, i32_ty, 1);
    let two = i32_const(&mut module, i32_ty, 2);
    let _ = i32_const(&mut module, i32_ty, 4);
    let _ = i32_const(&mut module, i32_ty, 7);
    let _ = i32_const(&mut module, i32_ty, 8);
    let f1 = add_constant(
        &mut module,
        f32_ty,
        Constant::Float {
            bits: u64::from(1.0f32.to_bits()),
            width: 32,
        },
    );
    let f2 = add_constant(
        &mut module,
        f32_ty,
        Constant::Float {
            bits: u64::from(2.0f32.to_bits()),
            width: 32,
        },
    );
    let pos_vec = add_constant(
        &mut module,
        vec4_ty,
        Constant::Aggregate {
            elements: vec![f1.into(), f2.into(), f2.into(), f1.into()],
        },
    );
    let byte_zero = add_constant(&mut module, i8_ty, Constant::Integer { value: 0, width: 8 });
    let module_count = module.module_value_count();
    let mesh_arg = module_count;
    let tid_arg = module_count + 1;
    let body = FunctionBody {
        slot: mesh_slot,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![ValueKind::Argument, ValueKind::Argument],
        local_types: vec![ptr7_mesh, i32_ty],
        instructions: vec![
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: pos_ty,
                callee: pos_fn,
                args: vec![mesh_arg, tid_arg, pos_vec],
                varargs: Vec::new(),
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: vdata_ty,
                callee: vdata_fn,
                args: vec![mesh_arg, zero, tid_arg, pos_vec],
                varargs: Vec::new(),
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: pdata_ty,
                callee: pdata_fn,
                args: vec![mesh_arg, zero, zero, pos_vec],
                varargs: Vec::new(),
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: index_ty,
                callee: index_fn,
                args: vec![mesh_arg, zero, byte_zero],
                varargs: Vec::new(),
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: count_ty,
                callee: count_fn,
                args: vec![mesh_arg, two],
                varargs: Vec::new(),
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: clip_ty,
                callee: clip_fn,
                args: vec![mesh_arg, zero, zero, f1],
                varargs: Vec::new(),
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: pid_ty,
                callee: pid_fn,
                args: vec![mesh_arg, zero, tid_arg],
                varargs: Vec::new(),
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![None, None, None, None, None, None, None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    module.functions.push(body);
    module.globals[mesh_slot as usize].is_proto = false;
    let outputs = module.metadata.node(Vec::new());
    let version = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 2),
        metadata_int(&mut module, i32_ty, 7),
        metadata_int(&mut module, i32_ty, 0),
    );
    let string = |module: &mut Module, text: &str| module.metadata_string(text);
    let pos_out = md_node!(
        module,
        string(&mut module, "air.position"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "float4"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "position"),
    );
    let col_out = md_node!(
        module,
        string(&mut module, "air.mesh_vertex_data"),
        metadata_int(&mut module, i32_ty, 0),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "float4"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "color"),
    );
    let tint_out = md_node!(
        module,
        string(&mut module, "air.mesh_primitive_data"),
        metadata_int(&mut module, i32_ty, 0),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "float4"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "tint"),
    );
    let clip_out = md_node!(
        module,
        string(&mut module, "air.clip_distance"),
        string(&mut module, "air.clip_distance_array_size"),
        metadata_int(&mut module, i32_ty, 2),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "float"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "clip"),
    );
    let pid_out = md_node!(
        module,
        string(&mut module, "air.primitive_id"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "primitive_id"),
    );
    let vertex_list = module.metadata.node(vec![
        MdRef::Item(pos_out),
        MdRef::Item(col_out),
        MdRef::Item(clip_out),
    ]);
    let prim_list = md_node!(module, MdRef::Item(tint_out), MdRef::Item(pid_out));
    let mesh_type = md_node!(
        module,
        string(&mut module, "air.mesh_type_info"),
        MdRef::Item(vertex_list),
        MdRef::Item(prim_list),
        metadata_int(&mut module, i32_ty, 8),
        metadata_int(&mut module, i32_ty, 4),
        string(&mut module, "air.triangle"),
    );
    let mesh_arg_node = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 0),
        string(&mut module, "air.mesh"),
        MdRef::Item(mesh_type),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "mesh<V, P, 8, 4, triangle>"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "out"),
    );
    let tid_node = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 1),
        string(&mut module, "air.thread_index_in_threadgroup"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "tid"),
    );
    let inputs = module
        .metadata
        .node(vec![MdRef::Item(mesh_arg_node), MdRef::Item(tid_node)]);
    let function = make_function_value(&mut module, mesh_fn_ty, mesh_slot);
    let entry = entry_node(&mut module, function, outputs, inputs);
    module.metadata.named.extend([
        ("air.version".to_owned(), vec![MdRef::Item(version)]),
        ("air.mesh".to_owned(), vec![MdRef::Item(entry)]),
    ]);
    let _ = vec3_ty;
    air::encode(&module).unwrap()
}

#[test]
fn air_mesh_instrumentation_mirrors_vertex_primitive_and_index_writes() {
    let bitcode = build_mesh_module();
    let instrumented =
        air::mesh::instrument_mesh_output(&bitcode, "mesh_main", &[0]).expect("mesh instrument");
    assert_eq!(instrumented.buffer_index, 1);
    assert_eq!(instrumented.output.max_vertices, 8);
    assert_eq!(instrumented.output.max_primitives, 4);
    assert_eq!(instrumented.output.vertex_slot.len(), 3);
    assert_eq!(instrumented.output.vertex_slot[0].name, "position");
    assert_eq!(instrumented.output.vertex_slot[1].name, "color");
    assert_eq!(instrumented.output.vertex_slot[2].name, "clip");
    assert_eq!(
        instrumented.output.vertex_slot[2].built_in,
        Some(MeshBuiltIn::ClipDistance)
    );
    assert_eq!(
        instrumented.output.vertex_slot[2].leaf[0].kind,
        LeafKind::Vector {
            scalar: ScalarType {
                kind: InterfaceScalarKind::Float,
                width: 32,
            },
            count: 2,
        }
    );
    assert_eq!(instrumented.output.primitive_slot.len(), 2);
    assert_eq!(instrumented.output.primitive_slot[0].name, "tint");
    assert_eq!(instrumented.output.primitive_slot[1].name, "primitive_id");
    assert_eq!(
        instrumented.output.primitive_slot[1].built_in,
        Some(MeshBuiltIn::PrimitiveId)
    );
    assert!(instrumented.output.index_slot.is_some());
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let interface = air::interface::parse(&decoded);
    let entry = interface.by_name("mesh_main").expect("mesh entry");
    assert!(entry.arguments.iter().any(|arg| arg.kind == "air.buffer"));
    assert!(
        entry
            .arguments
            .iter()
            .any(|arg| arg.kind == "air.threadgroup_position_in_grid")
    );
    assert!(
        entry
            .arguments
            .iter()
            .any(|arg| arg.kind == "air.threadgroups_per_grid")
    );
    let reencoded = air::encode(&decoded).unwrap();
    air::decode(&reencoded).unwrap();
}

fn build_object_module() -> Vec<u8> {
    let mut module = Module {
        triple: "air64_v27-apple-macosx15.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = add_type(&mut module, Type::Void);
    let i32_ty = add_type(&mut module, Type::Integer(32));
    let vec3_ty = add_type(
        &mut module,
        Type::Vector {
            count: 3,
            element: i32_ty,
            scalable: false,
        },
    );
    let payload_struct = add_type(
        &mut module,
        Type::Struct {
            name: "Payload".to_owned(),
            packed: false,
            elements: vec![i32_ty],
            opaque: false,
        },
    );
    let ptr6_payload = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: payload_struct,
            address_space: 6,
        },
    );
    let grid_props = add_type(
        &mut module,
        Type::Struct {
            name: "_mesh_grid_properties_t".to_owned(),
            packed: false,
            elements: Vec::new(),
            opaque: true,
        },
    );
    let ptr3_props = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: grid_props,
            address_space: 3,
        },
    );
    let (grid_fn, grid_ty) = add_global_function(
        &mut module,
        "air.set_threadgroups_per_grid_mesh_properties",
        void_ty,
        vec![ptr3_props, vec3_ty],
        false,
    );
    let (obj_fn, obj_ty) = add_global_function(
        &mut module,
        "object_main",
        void_ty,
        vec![ptr6_payload, ptr3_props],
        false,
    );
    let zero = i32_const(&mut module, i32_ty, 0);
    let one = i32_const(&mut module, i32_ty, 1);
    let two = i32_const(&mut module, i32_ty, 2);
    let five = i32_const(&mut module, i32_ty, 5);
    let _ = i32_const(&mut module, i32_ty, 4);
    let grid_vec = add_constant(
        &mut module,
        vec3_ty,
        Constant::Aggregate {
            elements: vec![two.into(), one.into(), one.into()],
        },
    );
    let module_count = module.module_value_count();
    let payload_arg = module_count;
    let props_arg = module_count + 1;
    let gep_ptr_ty = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: i32_ty,
            address_space: 6,
        },
    );
    let gep_result = module_count + 2;
    let body = FunctionBody {
        slot: obj_fn,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Instruction,
        ],
        local_types: vec![ptr6_payload, ptr3_props, gep_ptr_ty],
        instructions: vec![
            Instruction::Gep {
                flags: 1,
                pointee_ty: payload_struct,
                result_type: gep_ptr_ty,
                operands: vec![payload_arg, zero, zero],
            },
            Instruction::Store {
                value: five,
                pointer: gep_result,
                alignment: 3,
                volatile: false,
                ordering: 0,
                syncscope: 0,
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: grid_ty,
                callee: grid_fn,
                args: vec![props_arg, grid_vec],
                varargs: Vec::new(),
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![Some(gep_result), None, None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    module.functions.push(body);
    module.globals[obj_fn as usize].is_proto = false;
    let string = |module: &mut Module, text: &str| module.metadata_string(text);
    let layout_field = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 0),
        metadata_int(&mut module, i32_ty, 4),
        metadata_int(&mut module, i32_ty, 0),
        string(&mut module, "uint"),
        string(&mut module, "meshlet"),
    );
    let arg0 = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 0),
        string(&mut module, "air.payload"),
        string(&mut module, "air.struct_type_info"),
        MdRef::Item(layout_field),
        string(&mut module, "air.arg_type_size"),
        metadata_int(&mut module, i32_ty, 4),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "Payload"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "payload"),
    );
    let arg1 = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 1),
        string(&mut module, "air.mesh_grid_properties"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "mesh_grid_properties"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "grid"),
    );
    let inputs = module
        .metadata
        .node(vec![MdRef::Item(arg0), MdRef::Item(arg1)]);
    let outputs = module.metadata.node(Vec::new());
    let function = make_function_value(&mut module, obj_ty, obj_fn);
    let entry = entry_node(&mut module, function, outputs, inputs);
    module
        .metadata
        .named
        .push(("air.object".to_owned(), vec![MdRef::Item(entry)]));
    air::encode(&module).unwrap()
}

#[test]
fn air_object_instrumentation_mirrors_payload_and_grid() {
    let bitcode = build_object_module();
    let instrumented = air::mesh::instrument_object_output(&bitcode, "object_main", &[0])
        .expect("object instrument");
    assert_eq!(instrumented.buffer_index, 1);
    assert_eq!(instrumented.output.payload_bytes, 16);
    assert_eq!(instrumented.output.slot_stride, 48);
    assert_eq!(instrumented.output.payload_leaf.len(), 1);
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let interface = air::interface::parse(&decoded);
    let entry = interface.by_name("object_main").expect("object entry");
    assert!(entry.arguments.iter().any(|arg| arg.kind == "air.buffer"));
    assert!(
        entry
            .arguments
            .iter()
            .any(|arg| arg.kind == "air.threadgroups_per_grid")
    );
    let reencoded = air::encode(&decoded).unwrap();
    air::decode(&reencoded).unwrap();
}

fn build_tess_module() -> Vec<u8> {
    let mut module = Module {
        triple: "air64_v27-apple-macosx15.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = add_type(&mut module, Type::Void);
    let i32_ty = add_type(&mut module, Type::Integer(32));
    let f32_ty = add_type(&mut module, Type::Float);
    let vec2_ty = add_type(
        &mut module,
        Type::Vector {
            count: 2,
            element: f32_ty,
            scalable: false,
        },
    );
    let vec3_ty = add_type(
        &mut module,
        Type::Vector {
            count: 3,
            element: f32_ty,
            scalable: false,
        },
    );
    let vec4_ty = add_type(
        &mut module,
        Type::Vector {
            count: 4,
            element: f32_ty,
            scalable: false,
        },
    );
    let cp_ty = add_type(
        &mut module,
        Type::Struct {
            name: "ControlPoint".to_owned(),
            packed: false,
            elements: vec![vec4_ty],
            opaque: false,
        },
    );
    let ptr2_cp = add_type(
        &mut module,
        Type::TypedPointer {
            pointee: cp_ty,
            address_space: 2,
        },
    );
    let out_ty = add_type(
        &mut module,
        Type::Struct {
            name: "payload".to_owned(),
            packed: true,
            elements: vec![vec4_ty, vec3_ty],
            opaque: false,
        },
    );
    let (tess_fn, tess_ty) = add_global_function(
        &mut module,
        "tess_main",
        out_ty,
        vec![ptr2_cp, vec2_ty, i32_ty],
        false,
    );
    let _ = i32_const(&mut module, i32_ty, 4);
    let one = add_constant(
        &mut module,
        f32_ty,
        Constant::Float {
            bits: u64::from(1.0f32.to_bits()),
            width: 32,
        },
    );
    let pos = add_constant(
        &mut module,
        vec4_ty,
        Constant::Aggregate {
            elements: vec![one.into(), one.into(), one.into(), one.into()],
        },
    );
    let normal = add_constant(
        &mut module,
        vec3_ty,
        Constant::Aggregate {
            elements: vec![one.into(), one.into(), one.into()],
        },
    );
    let result = add_constant(
        &mut module,
        out_ty,
        Constant::Aggregate {
            elements: vec![pos.into(), normal.into()],
        },
    );
    let module_count = module.module_value_count();
    let body = FunctionBody {
        slot: tess_fn,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![ValueKind::Argument; 3],
        local_types: vec![ptr2_cp, vec2_ty, i32_ty],
        instructions: vec![Instruction::Ret {
            operand: Some(result),
        }],
        instruction_values: vec![None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    };
    module.functions.push(body);
    module.globals[tess_fn as usize].is_proto = false;
    let string = |module: &mut Module, text: &str| module.metadata_string(text);
    let position_out = md_node!(
        module,
        string(&mut module, "air.position"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "float4"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "position"),
    );
    let normal_out = md_node!(
        module,
        string(&mut module, "air.vertex_output"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "float3"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "normal"),
    );
    let outputs = module
        .metadata
        .node(vec![MdRef::Item(position_out), MdRef::Item(normal_out)]);
    let control_points = md_node!(
        module,
        string(&mut module, "air.patch_control_point_function"),
    );
    let arg0 = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 0),
        string(&mut module, "air.patch_control_point_input"),
        MdRef::Item(control_points),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "ControlPoint"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "patch"),
    );
    let arg1 = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 1),
        string(&mut module, "air.position_in_patch"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "float2"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "position_in_patch"),
    );
    let arg2 = md_node!(
        module,
        metadata_int(&mut module, i32_ty, 2),
        string(&mut module, "air.patch_id"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "patch_id"),
    );
    let inputs = md_node!(
        module,
        MdRef::Item(arg0),
        MdRef::Item(arg1),
        MdRef::Item(arg2),
    );
    let patch = md_node!(
        module,
        string(&mut module, "air.patch"),
        string(&mut module, "quad"),
        string(&mut module, "air.patch_control_point"),
        metadata_int(&mut module, i32_ty, 4),
    );
    let function = make_function_value(&mut module, tess_ty, tess_fn);
    let entry = md_node!(
        module,
        function,
        MdRef::Item(outputs),
        MdRef::Item(inputs),
        MdRef::Item(patch),
    );
    module
        .metadata
        .named
        .push(("air.vertex".to_owned(), vec![MdRef::Item(entry)]));
    let _ = void_ty;
    air::encode(&module).unwrap()
}

#[test]
fn air_tessellation_instrumentation_captures_records_and_cage() {
    let bitcode = build_tess_module();
    let spec = TessInstrumentSpec {
        max_records: 8,
        patch_start: 0,
        patch_count: 4,
        control_points: 4,
        base_instance: 0,
    };
    let instrumented = air::tess::instrument_tess_output(&bitcode, "tess_main", &[0], &spec)
        .expect("tess instrument");
    assert_eq!(instrumented.buffer_index, 1);
    assert_eq!(instrumented.output.tesscoord_components, 2);
    assert_eq!(instrumented.output.record_capacity, 8);
    assert_eq!(instrumented.output.slot.len(), 2);
    assert_eq!(instrumented.output.slot[0].name, "position");
    assert_eq!(instrumented.output.slot[1].name, "normal");
    let cage = instrumented.output.cage.as_ref().expect("cage");
    assert_eq!(cage.control_points, 4);
    assert_eq!(cage.capacity, 4);
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let interface = air::interface::parse(&decoded);
    let entry = interface.by_name("tess_main").expect("tess entry");
    assert_eq!(entry.stage, ShaderStage::Vertex);
    assert_eq!(entry.patch.as_ref().unwrap().domain, "quad");
    assert_eq!(entry.arguments.len(), 4);
    assert_eq!(entry.arguments[3].kind, "air.buffer");
    assert_eq!(entry.arguments[3].location_index, Some(1));
    let reencoded = air::encode(&decoded).unwrap();
    air::decode(&reencoded).unwrap();
}

#[test]
fn metallib_container_rewrites_air_mesh_and_tess_bitcode() {
    let bitcode = build_mesh_module();
    let library = library_with_bitcode(&[FixtureFunctionBitcode {
        name: "mesh_main".to_owned(),
        program: 3,
        reflection: None,
        bitcode: Some(bitcode.clone()),
    }]);
    let instrumented = air::mesh::instrument_mesh_output(&bitcode, "mesh_main", &[]).unwrap();
    let updated = replace_bitcode(&library, "mesh_main", &instrumented.bitcode).unwrap();
    let parsed = Library::parse(&updated).unwrap();
    let updated_bitcode = parsed.functions[0].bitcode.as_ref().unwrap();
    let decoded = air::decode(updated_bitcode).unwrap();
    assert!(
        air::interface::parse(&decoded)
            .by_name("mesh_main")
            .unwrap()
            .arguments
            .iter()
            .any(|arg| arg.kind == "air.buffer")
    );
}
