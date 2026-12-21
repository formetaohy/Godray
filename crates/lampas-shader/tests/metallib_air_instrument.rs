use lampas_shader::metallib::air;
use lampas_shader::metallib::container::{Library, replace_bitcode};
use lampas_shader::metallib::fixture::{FixtureFunctionBitcode, library_with_bitcode};
use lampas_shader::trace::{Invocation, TraceStage};

fn build_kernel_module() -> (air::ir::Module, u32) {
    use air::ir::*;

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
    let function_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: vec![ptr1, vec3],
    });
    let function_ptr = module.ensure_type(Type::TypedPointer {
        pointee: function_ty,
        address_space: 0,
    });

    let global = GlobalValue {
        kind: GlobalKind::Function,
        name: "main".to_owned(),
        type_id: function_ty,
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
        is_proto: false,
        calling_convention: 0,
        aliasee: 0,
        address_space: 0,
        metadata: Vec::new(),
    };
    module.globals.push(global);
    module.value_kinds.push(ValueKind::Global(0));
    module.value_types.push(function_ptr);
    for value in [0i64, 1, 4, 8] {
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
    let ptr_arg = module_count;
    let gid_arg = module_count + 1;
    let extract = module_count + 2;
    let gep = module_count + 3;
    let loaded = module_count + 4;
    let zero = 1u32;
    let instructions = vec![
        Instruction::ExtractElement {
            vector: gid_arg,
            index: zero,
            result_ty: i32_ty,
        },
        Instruction::Gep {
            flags: 1,
            pointee_ty: i32_ty,
            result_type: ptr1,
            operands: vec![ptr_arg, extract],
        },
        Instruction::Load {
            result_ty: i32_ty,
            pointer: gep,
            alignment: 3,
            volatile: false,
            ordering: 0,
            syncscope: 0,
        },
        Instruction::Store {
            value: loaded,
            pointer: gep,
            alignment: 3,
            volatile: false,
            ordering: 0,
            syncscope: 0,
        },
        Instruction::Ret { operand: None },
    ];
    module.functions.push(FunctionBody {
        slot: 0,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Instruction,
            ValueKind::Instruction,
            ValueKind::Instruction,
        ],
        local_types: vec![ptr1, vec3, i32_ty, ptr1, i32_ty],
        instructions,
        instruction_values: vec![Some(extract), Some(gep), Some(loaded), None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    });

    let make_int = |module: &mut air::ir::Module, value: i64| -> MdRef {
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
    let string = |module: &mut air::ir::Module, text: &str| module.metadata_string(text);
    let layout_offset = make_int(&mut module, 0);
    let layout_size = make_int(&mut module, 4);
    let layout_count = make_int(&mut module, 0);
    let layout_type = string(&mut module, "uint");
    let layout_name = string(&mut module, "out");
    let second_offset = make_int(&mut module, 4);
    let second_size = make_int(&mut module, 8);
    let second_count = make_int(&mut module, 0);
    let second_type = string(&mut module, "bfloat4");
    let second_name = string(&mut module, "scale");
    let layout_node = module.metadata.node(vec![
        layout_offset,
        layout_size,
        layout_count,
        layout_type,
        layout_name,
        second_offset,
        second_size,
        second_count,
        second_type,
        second_name,
    ]);
    let struct_key = string(&mut module, "air.struct_type_info");
    let arg0 = vec![
        make_int(&mut module, 0),
        string(&mut module, "air.buffer"),
        string(&mut module, "air.location_index"),
        make_int(&mut module, 0),
        make_int(&mut module, 1),
        string(&mut module, "air.read_write"),
        string(&mut module, "air.address_space"),
        make_int(&mut module, 1),
        struct_key,
        MdRef::Item(layout_node),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "out"),
    ];
    let node0 = module.metadata.node(arg0);
    let mut arg1 = vec![
        make_int(&mut module, 1),
        string(&mut module, "air.thread_position_in_grid"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint3"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "gid"),
    ];
    let node1 = module.metadata.node(std::mem::take(&mut arg1));
    let inputs = module
        .metadata
        .node(vec![MdRef::Item(node0), MdRef::Item(node1)]);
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

#[test]
fn air_interface_and_reflection_cover_metadata_arguments() {
    let (module, _) = build_kernel_module();
    let bitcode = air::encode(&module).expect("encode");
    let decoded = air::decode(&bitcode).expect("decode");
    let interface = air::interface::parse(&decoded);
    assert_eq!(interface.entries.len(), 1);
    let entry = &interface.entries[0];
    assert_eq!(entry.function, "main");
    assert_eq!(entry.stage, lampas_shader::ShaderStage::Compute);
    assert_eq!(entry.arguments.len(), 2);
    assert_eq!(entry.arguments[0].kind, "air.buffer");
    assert_eq!(entry.arguments[0].location_index, Some(0));
    assert_eq!(entry.arguments[0].arg_name.as_deref(), Some("out"));
    let layout = entry.arguments[0].layout.as_ref().expect("layout");
    assert_eq!(layout.fields.len(), 2);
    assert_eq!(layout.fields[0].offset, 0);
    assert_eq!(layout.fields[0].size, 4);
    assert_eq!(layout.fields[0].type_name, "uint");
    assert_eq!(layout.fields[0].name, "out");
    assert_eq!(layout.fields[1].offset, 4);
    assert_eq!(layout.fields[1].size, 8);
    assert_eq!(layout.fields[1].type_name, "bfloat4");
    assert_eq!(layout.fields[1].name, "scale");
    assert_eq!(entry.arguments[1].kind, "air.thread_position_in_grid");

    let reflection = air::interface::reflection(&decoded, "main").expect("reflection");
    assert_eq!(reflection.bindings.len(), 1);
    assert_eq!(reflection.bindings[0].name, "out");
    assert_eq!(reflection.bindings[0].register, 0);
    assert_eq!(
        reflection.bindings[0].kind,
        lampas_shader::BindingKind::StorageBuffer { read_only: false }
    );
    let layout = reflection.bindings[0]
        .layout
        .as_ref()
        .expect("buffer layout");
    let members = layout.members();
    assert_eq!(members.len(), 2);
    assert_eq!(
        members[1].ty,
        lampas_shader::LayoutType::Vector {
            scalar: lampas_shader::ScalarType {
                kind: lampas_shader::ScalarKind::BFloat16,
                width: 16,
            },
            count: 4,
        }
    );
}

#[test]
fn metallib_reflection_falls_back_to_air_metadata() {
    let (module, _) = build_kernel_module();
    let bitcode = air::encode(&module).unwrap();
    let library = library_with_bitcode(&[FixtureFunctionBitcode {
        name: "main".to_owned(),
        program: 2,
        reflection: None,
        bitcode: Some(bitcode.clone()),
    }]);
    let reflection = lampas_shader::metallib::reflection(&library, "main")
        .expect("air fallback")
        .expect("entry exists");
    assert_eq!(reflection.stage, lampas_shader::ShaderStage::Compute);
    assert_eq!(reflection.bindings.len(), 1);
    assert_eq!(reflection.bindings[0].name, "out");
}

#[test]
fn air_counts_instrumentation_adds_buffer_argument_and_atomic_calls() {
    let (module, _) = build_kernel_module();
    let bitcode = air::encode(&module).unwrap();
    let instrumented =
        air::instrument::instrument_counts(&bitcode, "main", TraceStage::Compute, &[1])
            .expect("instrument counts");
    assert_eq!(instrumented.buffer_index, 2);
    assert_eq!(instrumented.layout.blocks.len(), 1);
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let interface = air::interface::parse(&decoded);
    let entry = &interface.entries[0];
    assert_eq!(entry.arguments.len(), 3);
    assert_eq!(entry.arguments[2].kind, "air.buffer");
    assert_eq!(entry.arguments[2].location_index, Some(2));
    assert!(
        decoded
            .globals
            .iter()
            .any(|global| global.name == "air.atomic.global.add.u.i32" && global.is_proto)
    );
    let body = decoded.function_body(0).expect("body");
    let call_count = body
        .instructions
        .iter()
        .filter(|instruction| matches!(instruction, air::ir::Instruction::Call { .. }))
        .count();
    assert_eq!(call_count, 1);
    let reencoded = air::encode(&decoded).expect("re-encode");
    air::decode(&reencoded).expect("decode re-encoded");
}

#[test]
fn air_trace_instrumentation_adds_records_and_metadata() {
    let (module, _) = build_kernel_module();
    let bitcode = air::encode(&module).unwrap();
    let instrumented = air::instrument::instrument_trace(
        &bitcode,
        "main",
        TraceStage::Compute,
        Invocation::Compute { x: 1, y: 2, z: 0 }.into(),
        4,
        &[1],
    )
    .expect("instrument trace");
    assert_eq!(instrumented.buffer_index, 2);
    assert!(!instrumented.points.is_empty());
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let interface = air::interface::parse(&decoded);
    let entry = &interface.entries[0];
    assert_eq!(entry.arguments.len(), 3);
    assert_eq!(entry.arguments[2].kind, "air.buffer");
    assert_eq!(entry.arguments[2].location_index, Some(2));
    let body = decoded.function_body(0).expect("body");
    assert!(
        body.instructions
            .iter()
            .any(|instruction| matches!(instruction, air::ir::Instruction::Alloca { .. }))
    );
    let stores = body
        .instructions
        .iter()
        .filter(|instruction| matches!(instruction, air::ir::Instruction::Store { .. }))
        .count();
    assert!(stores > 4, "expected trace record stores, found {stores}");
    let reencoded = air::encode(&decoded).expect("re-encode");
    air::decode(&reencoded).expect("decode re-encoded");
}

#[test]
fn air_workgroup_trace_instruments_guard_counter_and_builtins() {
    use lampas_shader::trace::TraceScope;
    let (module, _) = build_kernel_module();
    let bitcode = air::encode(&module).unwrap();
    let instrumented = air::instrument::instrument_trace(
        &bitcode,
        "main",
        TraceStage::Compute,
        TraceScope::Workgroup {
            workgroup: [1, 2, 3],
        },
        4,
        &[1],
    )
    .expect("instrument workgroup trace");
    assert_eq!(instrumented.buffer_index, 2);
    assert_eq!(instrumented.buffer_bytes, 6 * 64);
    assert_eq!(instrumented.counter_offset, Some(5 * 64));
    let decoded = air::decode(&instrumented.bitcode).expect("decode instrumented");
    let interface = air::interface::parse(&decoded);
    let entry = &interface.entries[0];
    for kind in [
        "air.threadgroup_position_in_grid",
        "air.thread_index_in_threadgroup",
        "air.thread_index_in_simdgroup",
    ] {
        assert!(
            entry.arguments.iter().any(|argument| argument.kind == kind),
            "missing builtin {kind}"
        );
    }
    assert!(
        decoded
            .globals
            .iter()
            .any(|global| global.name == "air.atomic.global.add.u.i32" && global.is_proto)
    );
    let body = decoded.function_body(0).expect("body");
    assert!(
        body.instructions
            .iter()
            .filter(|instruction| matches!(instruction, air::ir::Instruction::Call { .. }))
            .count()
            > 0,
        "workgroup trace must allocate record slots with an atomic add"
    );
    let stores = body
        .instructions
        .iter()
        .filter(|instruction| matches!(instruction, air::ir::Instruction::Store { .. }))
        .count();
    assert!(stores > 4, "expected trace record stores, found {stores}");
    let reencoded = air::encode(&decoded).expect("re-encode");
    air::decode(&reencoded).expect("decode re-encoded");
}

#[test]
fn container_replace_bitcode_updates_function_module() {
    let (module, _) = build_kernel_module();
    let bitcode = air::encode(&module).unwrap();
    let library = library_with_bitcode(&[FixtureFunctionBitcode {
        name: "main".to_owned(),
        program: 2,
        reflection: None,
        bitcode: Some(bitcode),
    }]);
    let instrumented = air::instrument::instrument_counts(
        &library_function_bitcode(&library),
        "main",
        TraceStage::Compute,
        &[1],
    )
    .expect("instrument");
    let updated = replace_bitcode(&library, "main", &instrumented.bitcode).expect("replace");
    let parsed = Library::parse(&updated).expect("parse updated library");
    assert_eq!(parsed.functions.len(), 1);
    let extracted = parsed.functions[0].bitcode.as_ref().expect("bitcode");
    let decoded = air::decode(extracted).expect("decode updated");
    assert!(
        decoded
            .globals
            .iter()
            .any(|global| global.name == "air.atomic.global.add.u.i32")
    );
}

fn library_function_bitcode(library: &[u8]) -> Vec<u8> {
    let parsed = Library::parse(library).expect("parse library");
    parsed.functions[0]
        .bitcode
        .clone()
        .expect("library carries bitcode")
}
