use lampas_shader::metallib::air;
use lampas_shader::metallib::air::ir::*;
use lampas_shader::msl::{self, CompileOptions};
use lampas_shader::reflect::ShaderStage;

fn fragment_air_fixture() -> Vec<u8> {
    let mut module = Module {
        triple: "air64_v26-apple-macosx14.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = module.ensure_type(Type::Void);
    let main_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: Vec::new(),
    });
    let main_ptr = module.ensure_type(Type::TypedPointer {
        pointee: main_ty,
        address_space: 0,
    });
    let main_index = module.globals.len() as u32;
    module.globals.push(GlobalValue {
        kind: GlobalKind::Function,
        name: "main".to_owned(),
        type_id: main_ty,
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
    module.value_types.push(main_ptr);
    module.functions.push(FunctionBody {
        slot: main_index,
        first_local: 0,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: Vec::new(),
        local_types: Vec::new(),
        instructions: vec![Instruction::Ret { operand: None }],
        instruction_values: vec![None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    });
    let function_value = module.metadata.value(main_ptr, 0);
    let outputs = module.metadata.node(Vec::new());
    let inputs = module.metadata.node(Vec::new());
    let entry = module.metadata.node(vec![
        MdRef::Item(function_value),
        MdRef::Item(outputs),
        MdRef::Item(inputs),
    ]);
    module
        .metadata
        .named
        .push(("air.fragment".to_owned(), vec![MdRef::Item(entry)]));
    air::encode(&module).expect("fragment fixture encodes")
}

#[test]
fn air_fragment_overdraw_instrumentation_keeps_argument_ids_valid() {
    let bitcode = fragment_air_fixture();
    let instrumented = air::overdraw::instrument_overdraw(&bitcode, "main", &[], 4096, 64)
        .expect("AIR overdraw instrumentation");
    assert_eq!(instrumented.buffer_index, 0);
    let module = air::decode(&instrumented.bitcode).expect("decode instrumented AIR");
    let interface = air::interface::parse(&module);
    let entry = interface
        .entry("main", Some(ShaderStage::Fragment))
        .expect("fragment entry");
    assert_eq!(entry.arguments.len(), 2);
    let buffer = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.buffer")
        .expect("overdraw buffer argument");
    assert_eq!(buffer.location_index, Some(0));
    assert_eq!(buffer.access, air::interface::Access::ReadWrite);
    assert_eq!(buffer.arg_name.as_deref(), Some("__lampas_overdraw_buffer"));
    let position = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.position")
        .expect("position argument");
    assert_eq!(position.param_index, 1);

    let module_count = module.module_value_count();
    let body = module
        .function_body(entry.global_index)
        .expect("fragment body");
    let mut extract_vectors = Vec::new();
    let mut buffer_cast = None;
    let mut pointer = None;
    let mut atomic_pointer = None;
    let atomic_callee = module
        .globals
        .iter()
        .position(|global| global.name == "air.atomic.global.add.u.i32")
        .map(|index| index as u32)
        .expect("atomic callee");
    for (index, instruction) in body.instructions.iter().enumerate() {
        let value = body.instruction_values.get(index).copied().flatten();
        match instruction {
            Instruction::ExtractElement { vector, .. } => extract_vectors.push(*vector),
            Instruction::Cast {
                opcode: 11,
                operand,
                ..
            } if *operand == module_count => buffer_cast = value,
            Instruction::Gep { operands, .. } => {
                if value.is_some() && operands.first() == buffer_cast.as_ref() {
                    pointer = value;
                }
            }
            Instruction::Call { callee, args, .. } if *callee == atomic_callee => {
                assert_eq!(args.len(), 5);
                atomic_pointer = Some(args[0]);
            }
            _ => {}
        }
    }
    assert_eq!(extract_vectors.len(), 2);
    assert!(
        extract_vectors
            .iter()
            .all(|vector| *vector == module_count + 1)
    );
    let pointer = pointer.expect("instrumented buffer GEP");
    assert_eq!(atomic_pointer, Some(pointer));
    assert!(
        module
            .constants
            .iter()
            .any(|entry| { matches!(entry.constant, Constant::Integer { value: 4096, .. }) })
    );
}

#[test]
fn msl_stage_io_and_overdraw_share_stage_in_position() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Params {
    float4 tint;
};
struct StageIn {
    float4 position [[position]];
    float4 color [[flat]];
    float2 uv [[attribute(0)]];
};
fragment float4 fragment_main(StageIn in [[stage_in]], constant Params& params [[buffer(0)]]) {
    return in.color * params.tint + float4(in.uv, 0.0, 0.0);
}
"#;
    let io = lampas_shader::stageio::msl(source, "fragment_main", &CompileOptions::default())
        .expect("stage io")
        .expect("fragment entry");
    let position = io
        .inputs
        .iter()
        .find(|column| column.name == "position")
        .expect("position column");
    assert_eq!(position.builtin.as_deref(), Some("Position"));
    assert!(position.location.is_none());
    let color = io
        .inputs
        .iter()
        .find(|column| column.name == "color")
        .expect("color column");
    assert!(color.flat);
    assert!(color.interpolation_known);
    let uv = io
        .inputs
        .iter()
        .find(|column| column.name == "uv")
        .expect("uv column");
    assert_eq!(uv.location, Some(0));
    assert!(!uv.flat);
    assert!(!uv.interpolation_known);

    let instrumented = msl::overdraw::instrument(
        source,
        &msl::overdraw::Config {
            function: "fragment_main".to_owned(),
            reserved_buffers: Vec::new(),
        },
        &CompileOptions::default(),
        4096,
        64,
    )
    .expect("MSL overdraw instrumentation");
    assert_eq!(instrumented.buffer_index, 1);
    let text = instrumented.source;
    assert!(text.contains("device metal::uint* __lampas_overdraw_buffer [[buffer(1)]]"));
    assert_eq!(text.matches("[[position]]").count(), 1);
    assert!(text.contains("static_cast<metal::uint>(in.position.x) % 4096u"));
    assert!(text.contains("static_cast<metal::uint>(in.position.y) % 64u"));
    assert!(text.contains("atomic_fetch_add_explicit"));
}

#[test]
fn overdraw_buffer_rejects_empty_and_truncated_inputs() {
    assert!(lampas_shader::overdraw::buffer_bytes(0, 64).is_err());
    assert!(lampas_shader::overdraw::buffer_bytes(64, 0).is_err());
    let bytes = 64u32.to_le_bytes();
    let decoded = lampas_shader::overdraw::decode(1, 1, &bytes).expect("decode coverage");
    assert_eq!(decoded, vec![64]);
    assert!(lampas_shader::overdraw::decode(2, 1, &bytes).is_err());
}
