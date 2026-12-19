use lampas_shader::metallib::air;
use lampas_shader::metallib::air::ir::*;
use lampas_shader::trace::TraceStage;

fn build_module(texture_array: bool, escaped_call: bool) -> (Module, u32) {
    let mut module = Module {
        triple: "air64_v26-apple-macosx14.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = module.ensure_type(Type::Void);
    let i32_ty = module.ensure_type(Type::Integer(32));
    let ptr1 = module.ensure_type(Type::TypedPointer {
        pointee: i32_ty,
        address_space: 1,
    });
    let vec3 = module.ensure_type(Type::Vector {
        count: 3,
        element: i32_ty,
        scalable: false,
    });
    let sample_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: vec![ptr1],
    });
    let helper_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: vec![ptr1],
    });
    let main_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: vec![ptr1, ptr1, vec3],
    });
    let function_ptr = module.ensure_type(Type::TypedPointer {
        pointee: main_ty,
        address_space: 0,
    });
    let sample_ptr = module.ensure_type(Type::TypedPointer {
        pointee: sample_ty,
        address_space: 0,
    });
    let helper_ptr = module.ensure_type(Type::TypedPointer {
        pointee: helper_ty,
        address_space: 0,
    });
    let array_ty = module.ensure_type(Type::Array {
        count: 2,
        element: i32_ty,
    });
    let global = |name: &str, type_id: u32, proto: bool| GlobalValue {
        kind: GlobalKind::Function,
        name: name.to_owned(),
        type_id,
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
        is_proto: proto,
        calling_convention: 0,
        aliasee: 0,
        address_space: 0,
        metadata: Vec::new(),
    };
    module.globals.push(global("main", main_ty, false));
    module
        .globals
        .push(global("air.sample_texture_2d.v4f32", sample_ty, true));
    module.globals.push(global("helper", helper_ty, true));
    module.value_kinds.push(ValueKind::Global(0));
    module.value_kinds.push(ValueKind::Global(1));
    module.value_kinds.push(ValueKind::Global(2));
    module.value_types.push(function_ptr);
    module.value_types.push(sample_ptr);
    module.value_types.push(helper_ptr);
    for value in [0i64, 1, 2, 4] {
        module.constants.push(ConstantEntry {
            ty: i32_ty,
            constant: Constant::Integer { value, width: 32 },
        });
        module
            .value_kinds
            .push(ValueKind::Constant(Constant::Integer { value, width: 32 }));
        module.value_types.push(i32_ty);
    }
    let module_count = module.module_value_count();
    let buffer_arg = module_count;
    let texture_arg = module_count + 1;
    let _grid_arg = module_count + 2;
    let mut next_value = module_count + 3;
    let zero = 3u32;
    let one = 4u32;
    let mut instructions = Vec::new();
    let mut instruction_values = Vec::new();
    let mut local_types = vec![ptr1, ptr1, vec3];
    let mut local_kinds = vec![
        ValueKind::Argument,
        ValueKind::Argument,
        ValueKind::Argument,
    ];
    let gep = next_value;
    next_value += 1;
    instructions.push(Instruction::Gep {
        flags: 1,
        pointee_ty: i32_ty,
        result_type: ptr1,
        operands: vec![buffer_arg, zero],
    });
    instruction_values.push(Some(gep));
    local_types.push(ptr1);
    local_kinds.push(ValueKind::Instruction);
    let loaded_value = next_value;
    next_value += 1;
    instructions.push(Instruction::Load {
        result_ty: i32_ty,
        pointer: gep,
        alignment: 3,
        volatile: false,
        ordering: 0,
        syncscope: 0,
    });
    instruction_values.push(Some(loaded_value));
    local_types.push(i32_ty);
    local_kinds.push(ValueKind::Instruction);
    instructions.push(Instruction::Store {
        value: loaded_value,
        pointer: gep,
        alignment: 3,
        volatile: false,
        ordering: 0,
        syncscope: 0,
    });
    instruction_values.push(None);
    let texture_handle = if texture_array {
        let array_gep = next_value;
        next_value += 1;
        instructions.push(Instruction::Gep {
            flags: 1,
            pointee_ty: array_ty,
            result_type: ptr1,
            operands: vec![texture_arg, zero, one],
        });
        instruction_values.push(Some(array_gep));
        local_types.push(ptr1);
        local_kinds.push(ValueKind::Instruction);
        let loaded_handle = next_value;
        instructions.push(Instruction::Load {
            result_ty: ptr1,
            pointer: array_gep,
            alignment: 3,
            volatile: false,
            ordering: 0,
            syncscope: 0,
        });
        instruction_values.push(Some(loaded_handle));
        local_types.push(ptr1);
        local_kinds.push(ValueKind::Instruction);
        loaded_handle
    } else {
        texture_arg
    };
    instructions.push(Instruction::Call {
        calling_convention: 0,
        tail_kind: 0,
        fast_math: 0,
        function_ty: sample_ty,
        callee: 1,
        args: vec![texture_handle],
        varargs: Vec::new(),
    });
    instruction_values.push(None);
    if escaped_call {
        instructions.push(Instruction::Call {
            calling_convention: 0,
            tail_kind: 0,
            fast_math: 0,
            function_ty: helper_ty,
            callee: 2,
            args: vec![buffer_arg],
            varargs: Vec::new(),
        });
        instruction_values.push(None);
    }
    instructions.push(Instruction::Ret { operand: None });
    instruction_values.push(None);
    module.functions.push(FunctionBody {
        slot: 0,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds,
        local_types,
        instructions,
        instruction_values,
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    });
    let make_int = |module: &mut Module, value: i64| -> MdRef {
        let id = module
            .constants
            .iter()
            .position(|entry| {
                matches!(
                    entry.constant,
                    Constant::Integer { value: entry_value, .. } if entry_value == value
                )
            })
            .map(|index| (module.globals.len() + index) as u32)
            .unwrap();
        module.i32_metadata(id)
    };
    let string = |module: &mut Module, text: &str| module.metadata_string(text);
    let buffer_fields = vec![
        make_int(&mut module, 0),
        string(&mut module, "air.buffer"),
        string(&mut module, "air.location_index"),
        make_int(&mut module, 0),
        make_int(&mut module, 1),
        string(&mut module, "air.read_write"),
        string(&mut module, "air.address_space"),
        make_int(&mut module, 1),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "out"),
    ];
    let buffer_node = module.metadata.node(buffer_fields);
    let texture_fields = vec![
        make_int(&mut module, 1),
        string(&mut module, "air.texture"),
        string(&mut module, "air.location_index"),
        make_int(&mut module, if texture_array { 4 } else { 0 }),
        make_int(&mut module, if texture_array { 2 } else { 1 }),
        string(&mut module, "air.sample"),
        string(&mut module, "air.arg_type_name"),
        string(
            &mut module,
            if texture_array {
                "array<texture2d<float, sample>, 2>"
            } else {
                "texture2d<float, sample>"
            },
        ),
        string(&mut module, "air.arg_name"),
        string(&mut module, "texture"),
    ];
    let texture_node = module.metadata.node(texture_fields);
    let grid_fields = vec![
        make_int(&mut module, 2),
        string(&mut module, "air.thread_position_in_grid"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint3"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "gid"),
    ];
    let grid_node = module.metadata.node(grid_fields);
    let inputs = module.metadata.node(vec![
        MdRef::Item(buffer_node),
        MdRef::Item(texture_node),
        MdRef::Item(grid_node),
    ]);
    let outputs = module.metadata.node(Vec::new());
    let fn_value = module.metadata.value(function_ptr, 0);
    let entry = module.metadata.node(vec![
        MdRef::Item(fn_value),
        MdRef::Item(outputs),
        MdRef::Item(inputs),
    ]);
    module
        .metadata
        .named
        .push(("air.kernel".to_owned(), vec![MdRef::Item(entry)]));
    (module, i32_ty)
}

fn atomic_call_count(module: &air::ir::Module) -> usize {
    module
        .functions
        .iter()
        .flat_map(|body| body.instructions.iter())
        .filter(|instruction| {
            matches!(
                instruction,
                Instruction::Call { callee, .. }
                    if module.global(*callee).is_some_and(|global| {
                        global.name == "air.atomic.global.add.u.i32"
                    })
            )
        })
        .count()
}

#[test]
fn air_access_trace_instruments_buffer_and_texture_sites() {
    let (module, _) = build_module(false, false);
    let bitcode = air::encode(&module).unwrap();
    let instrumented =
        air::access_trace::instrument_access_trace(&bitcode, "main", TraceStage::Compute, 64, &[1])
            .unwrap();
    assert!(!instrumented.unresolved);
    assert_eq!(instrumented.sites, 3);
    assert_eq!(instrumented.buffer_index, 2);
    let decoded = air::decode(&instrumented.bitcode).unwrap();
    let interface = air::interface::parse(&decoded);
    let entry = interface.by_name("main").unwrap();
    assert_eq!(entry.arguments.len(), 4);
    assert_eq!(entry.arguments[3].location_index, Some(2));
    assert_eq!(atomic_call_count(&decoded), 3);
    let reencoded = air::encode(&decoded).unwrap();
    air::decode(&reencoded).unwrap();
}

#[test]
fn air_access_trace_resolves_texture_array_elements() {
    let (module, _) = build_module(true, false);
    let bitcode = air::encode(&module).unwrap();
    let instrumented =
        air::access_trace::instrument_access_trace(&bitcode, "main", TraceStage::Compute, 64, &[])
            .unwrap();
    assert!(!instrumented.unresolved);
    assert_eq!(instrumented.sites, 3);
    assert_eq!(instrumented.buffer_index, 1);
    let decoded = air::decode(&instrumented.bitcode).unwrap();
    assert_eq!(atomic_call_count(&decoded), 3);
}

#[test]
fn air_access_trace_marks_escaped_buffer_calls_unresolved() {
    let (module, _) = build_module(false, true);
    let bitcode = air::encode(&module).unwrap();
    let instrumented =
        air::access_trace::instrument_access_trace(&bitcode, "main", TraceStage::Compute, 64, &[])
            .unwrap();
    assert!(instrumented.unresolved);
    assert_eq!(instrumented.sites, 0);
    assert_eq!(instrumented.bitcode, bitcode);
}
