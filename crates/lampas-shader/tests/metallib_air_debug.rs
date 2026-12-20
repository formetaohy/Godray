use lampas_shader::debug::SourceLocation;
use lampas_shader::dxil::bitcode::{Block, Entry};
use lampas_shader::metallib::air;
use lampas_shader::metallib::air::bitwrite::Writer;
use lampas_shader::trace::TraceStage;

fn chars(text: &[u8]) -> Vec<u64> {
    text.iter().map(|byte| u64::from(*byte)).collect()
}

fn debug_bitcode() -> Vec<u8> {
    let mut writer = Writer::new();
    writer.begin_block(8, 3);
    writer.record(1, &[1]);
    writer.record(2, &chars(b"air64-apple-macosx14.0.0"));
    writer.record(16, &chars(b"shader.metal"));

    writer.begin_block(17, 3);
    writer.record(1, &[9]);
    writer.record(2, &[]);
    writer.record(7, &[32]);
    writer.record(3, &[]);
    writer.record(25, &[0]);
    writer.record(25, &[1]);
    writer.record(25, &[2]);
    writer.record(21, &[0, 0, 3, 3, 1]);
    writer.record(21, &[0, 0]);
    writer.end_block();

    writer.record(
        8,
        &[
            6, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 109, 97, 105, 110,
        ],
    );

    writer.begin_block(11, 3);
    writer.record(1, &[1]);
    writer.record(4, &[0]);
    writer.record(4, &[2]);
    writer.end_block();

    writer.begin_block(12, 3);
    writer.record(1, &[1]);
    writer.record(20, &[3, 2, 3, 1, 0]);
    writer.record(35, &[12, 4, 3, 0]);
    writer.record(2, &[1, 2, 0]);
    writer.record(33, &[]);
    writer.record(44, &[4, 2, 3, 1, 0]);
    writer.record(35, &[13, 2, 3, 0]);
    writer.record(10, &[]);
    writer.record(35, &[14, 1, 3, 0]);
    writer.end_block();

    writer.begin_block(15, 4);
    writer.record(1, &chars(b"shader.metal"));
    writer.record(1, &chars(b"src"));
    writer.record(16, &[1, 1, 2]);
    writer.record(3, &[3]);
    writer.record(4, &chars(b"llvm.dbg.cu"));
    writer.record(10, &[3]);
    writer.end_block();

    writer.end_block();
    writer.finish()
}

#[test]
fn air_debug_locations_map_instructions_to_source() {
    let bitcode = debug_bitcode();
    let module = air::decode(&bitcode).expect("decode");
    let body = module.function_body(0).expect("body");
    assert_eq!(body.instructions.len(), 4);
    let expected = [
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            12,
            4,
        )),
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            12,
            4,
        )),
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            13,
            2,
        )),
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            14,
            1,
        )),
    ];
    assert_eq!(body.instruction_sources, expected);
    let info = air::instruction_debug_info(body);
    assert_eq!(info.language.as_deref(), Some("msl"));
    assert_eq!(info.line_table.len(), 4);
    assert_eq!(info.line_table[2].offset, 2);
    assert_eq!(info.line_table[2].line, 13);
    assert_eq!(info.line_table[2].column, 2);
    assert_eq!(info.line_table[2].file.as_deref(), Some("src/shader.metal"));

    let encoded = air::encode(&module).expect("debug metadata is stripped");
    let stripped = air::decode(&encoded).expect("decode stripped");
    let body = stripped.function_body(0).expect("stripped body");
    assert_eq!(body.instructions.len(), 4);
    assert!(body.instruction_sources.iter().all(Option::is_none));
}

fn write_block(writer: &mut Writer, block: &Block) {
    writer.begin_block(block.id, 4);
    for entry in &block.entries {
        match entry {
            Entry::Record(record) => writer.record(record.code, &record.fields),
            Entry::Block(sub) => write_block(writer, sub),
        }
    }
    writer.end_block();
}

fn with_debug_locations(encoded: &[u8], debug: &[&[u8]]) -> Vec<u8> {
    let base = air::decode(encoded)
        .expect("base decode")
        .metadata
        .refs
        .len() as u64;
    let mut tree = lampas_shader::dxil::bitcode::parse(encoded).expect("parse");
    for entry in &mut tree.entries {
        let Entry::Block(module) = entry else {
            continue;
        };
        if module.id != 8 {
            continue;
        }
        for entry in &mut module.entries {
            let Entry::Block(block) = entry else {
                continue;
            };
            if block.id == 15 {
                block
                    .entries
                    .push(Entry::Record(lampas_shader::dxil::bitcode::Record {
                        code: 1,
                        fields: chars(b"shader.metal"),
                    }));
                block
                    .entries
                    .push(Entry::Record(lampas_shader::dxil::bitcode::Record {
                        code: 1,
                        fields: chars(b"src"),
                    }));
                block
                    .entries
                    .push(Entry::Record(lampas_shader::dxil::bitcode::Record {
                        code: 16,
                        fields: vec![1, base + 1, base + 2],
                    }));
            }
            if block.id == 12 {
                let scope = base + 3;
                let mut updated = Vec::new();
                for entry in block.entries.drain(..) {
                    let code = match &entry {
                        Entry::Record(record) => Some(record.code),
                        Entry::Block(_) => None,
                    };
                    updated.push(entry);
                    let location = match code {
                        Some(6) => Some((9, 3)),
                        Some(20) => Some((11, 5)),
                        Some(10) => Some((12, 1)),
                        _ => None,
                    };
                    if let Some((line, column)) = location {
                        updated.push(Entry::Record(lampas_shader::dxil::bitcode::Record {
                            code: 35,
                            fields: vec![line, column, scope, 0],
                        }));
                    } else if matches!(code, Some(43) | Some(44)) {
                        updated.push(Entry::Record(lampas_shader::dxil::bitcode::Record {
                            code: 33,
                            fields: Vec::new(),
                        }));
                    }
                }
                block.entries = updated;
            }
        }
    }
    let mut writer = Writer::new();
    for entry in &tree.entries {
        if let Entry::Block(block) = entry {
            write_block(&mut writer, block);
        }
    }
    let _ = debug;
    writer.finish()
}

#[test]
fn air_counts_plan_carries_instruction_sources() {
    let (mut module, _) = build_kernel_with_sources();
    module.functions[0].instruction_sources.clear();
    let encoded = air::encode(&module).expect("encode");
    let bitcode = with_debug_locations(&encoded, &[]);
    let instrumented =
        air::instrument::instrument_counts(&bitcode, "main", TraceStage::Compute, &[1])
            .expect("instrument counts");
    let sources: Vec<_> = instrumented
        .layout
        .instructions
        .iter()
        .filter_map(|instruction| instruction.source.as_ref())
        .collect();
    assert!(!sources.is_empty());
    assert!(
        sources
            .iter()
            .any(|source| source.file.as_deref() == Some("src/shader.metal") && source.line == 9)
    );
}

#[test]
fn air_trace_points_carry_instruction_sources() {
    let (mut module, _) = build_kernel_with_sources();
    module.functions[0].instruction_sources.clear();
    let encoded = air::encode(&module).expect("encode");
    let bitcode = with_debug_locations(&encoded, &[]);
    let decoded = air::decode(&bitcode).expect("decode injected");
    let body = decoded.function_body(0).expect("body");
    assert_eq!(body.instruction_sources.len(), 5);
    assert_eq!(
        body.instruction_sources[0],
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            9,
            3
        ))
    );
    assert_eq!(
        body.instruction_sources[2],
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            11,
            5
        ))
    );
    assert_eq!(
        body.instruction_sources[1],
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            9,
            3
        ))
    );
    let instrumented = air::instrument::instrument_trace(
        &bitcode,
        "main",
        lampas_shader::trace::TraceStage::Compute,
        lampas_shader::trace::Invocation::Compute { x: 1, y: 2, z: 0 }.into(),
        4,
        &[1],
    )
    .expect("instrument trace");
    assert_eq!(instrumented.points.len(), 2);
    assert_eq!(
        instrumented.points[0].source,
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            9,
            3
        ))
    );
    assert_eq!(
        instrumented.points[1].source,
        Some(SourceLocation::new(
            Some("src/shader.metal".to_owned()),
            11,
            5
        ))
    );
    let info = air::instruction_debug_info(decoded.function_body(0).expect("body"));
    assert_eq!(info.language.as_deref(), Some("msl"));
    assert_eq!(info.line_table.len(), 5);
    assert_eq!(info.line_table[2].offset, 2);
    assert_eq!(info.line_table[2].line, 11);
}

fn build_kernel_with_sources() -> (air::ir::Module, u32) {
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
    module.globals.push(GlobalValue {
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
    });
    module.value_kinds.push(ValueKind::Global(0));
    module.value_types.push(function_ptr);
    for value in [0i64, 1, 4] {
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
    let instructions = vec![
        Instruction::ExtractElement {
            vector: gid_arg,
            index: 1,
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
        instruction_sources: vec![
            Some(SourceLocation::new(Some("shader.metal".to_owned()), 9, 3)),
            Some(SourceLocation::new(Some("shader.metal".to_owned()), 11, 5)),
            None,
            None,
            None,
        ],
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
    let node0_operands = vec![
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
    let node0 = module.metadata.node(node0_operands);
    let node1_operands = vec![
        make_int(&mut module, 1),
        string(&mut module, "air.thread_position_in_grid"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint3"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "gid"),
    ];
    let node1 = module.metadata.node(node1_operands);
    let inputs = module
        .metadata
        .node(vec![MdRef::Item(node0), MdRef::Item(node1)]);
    let outputs = module.metadata.node(Vec::new());
    let fn_value = module.metadata.value(function_ptr, 0);
    let entry_operands = vec![
        MdRef::Item(fn_value),
        MdRef::Item(outputs),
        MdRef::Item(inputs),
    ];
    let entry = module.metadata.node(entry_operands);
    module
        .metadata
        .named
        .push(("air.kernel".to_owned(), vec![MdRef::Item(entry)]));
    (module, i32_ty)
}
