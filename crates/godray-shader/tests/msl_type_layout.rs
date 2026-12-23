use godray_shader::stageio;
use godray_shader::{LayoutType, ScalarKind, ScalarType};

#[test]
fn msl_reflection_decodes_packed_numeric_and_encoded_float_layouts() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Encoded {
    bfloat scale;
    bfloat3 direction;
    packed_numeric_type<metal_fp4_e2m1_format, 8> weights;
    packed_numeric_type<metal_fp8_e5m2_format, 4> codes;
    packed_numeric_type<metal_fp8_e4m3_format, 3> triple;
    packed_numeric_type<uint4b_format, 2> nibbles;
    packed_numeric_type<int2b_format, 4> crumbs;
    vec<bfloat, 2> pair;
    float3x4 matrix;
};
kernel void cs(constant Encoded &params [[buffer(0)]], device float* out [[buffer(1)]]) {
    out[0] = float(params.scale);
}
"#;
    let reflection = godray_shader::msl::reflection(
        source,
        "cs",
        &godray_shader::msl::CompileOptions::default(),
    )
    .unwrap()
    .unwrap();
    let layout = &reflection.constant_buffers[0].layout;
    assert_eq!(layout.size(), 96);
    let members = layout.members();
    let expected = [
        ("bfloat16", 0, 2),
        ("bfloat16x3", 8, 8),
        ("float4_e2m1x8", 16, 4),
        ("float8_e5m2x4", 20, 4),
        ("float8_e4m3x3", 24, 3),
        ("uint4x2", 27, 1),
        ("int2x4", 28, 1),
        ("bfloat16x2", 32, 4),
        ("floatx4x3", 48, 48),
    ];
    for (member, (name, offset, size)) in members.iter().zip(expected) {
        assert_eq!(member.ty.type_name(), name);
        assert_eq!(member.offset, offset);
        assert_eq!(member.ty.size(), size);
    }
    assert_eq!(
        members[1].ty,
        LayoutType::Padded {
            inner: Box::new(LayoutType::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::BFloat16,
                    width: 16
                },
                count: 3,
            }),
            size: 8,
            align: 8,
        }
    );
}

#[test]
fn msl_signature_columns_format_encoded_floats_and_packed_numeric() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct VOut {
    float4 position [[position]];
    bfloat weight;
    packed_numeric_type<metal_fp8_e4m3_format, 3> codes;
    vec<bfloat, 2> pair;
    metal_fp4_e2m1_format nibble;
};
vertex VOut vs(uint vid [[vertex_id]]) {
    VOut out;
    out.position = float4(0.0);
    return out;
}
"#;
    let io = stageio::msl(source, "vs", &Default::default())
        .unwrap()
        .unwrap();
    let formats: Vec<(String, u8)> = io
        .outputs
        .iter()
        .map(|column| (column.format.clone(), column.components))
        .collect();
    assert_eq!(
        formats,
        vec![
            ("float4".to_owned(), 4),
            ("bfloat16".to_owned(), 1),
            ("float8_e4m3x3".to_owned(), 3),
            ("bfloat16x2".to_owned(), 2),
            ("float4_e2m1".to_owned(), 1),
        ]
    );
}

fn md_int(
    module: &mut godray_shader::metallib::air::ir::Module,
    value: i64,
) -> godray_shader::metallib::air::ir::MdRef {
    let id = module
        .constants
        .iter()
        .position(|entry| {
            matches!(
                entry.constant,
                godray_shader::metallib::air::ir::Constant::Integer { value: entry_value, .. }
                    if entry_value == value
            )
        })
        .map(|index| (module.globals.len() + index) as u32)
        .expect("constant exists");
    module.i32_metadata(id)
}

fn encoded_air_module() -> (godray_shader::metallib::air::ir::Module, Vec<u8>) {
    use godray_shader::metallib::air::ir::*;
    let mut module = Module {
        triple: "air64_v26-apple-macosx14.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = module.ensure_type(Type::Void);
    let i32_ty = module.ensure_type(Type::Integer(32));
    let function_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: Vec::new(),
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
        is_proto: true,
        calling_convention: 0,
        aliasee: 0,
        address_space: 0,
        metadata: Vec::new(),
    });
    module.value_kinds.push(ValueKind::Global(0));
    module.value_types.push(function_ptr);
    for value in [0i64, 1, 2, 4, 8, 16] {
        module.constants.push(ConstantEntry {
            ty: i32_ty,
            constant: Constant::Integer { value, width: 32 },
        });
        module
            .value_kinds
            .push(ValueKind::Constant(Constant::Integer { value, width: 32 }));
        module.value_types.push(i32_ty);
    }
    let string = |module: &mut Module, text: &str| module.metadata_string(text);
    let output_node =
        |module: &mut Module, kind: &str, type_name: &str, name: &str, location: u32| {
            let fields = vec![
                string(module, kind),
                string(module, "air.arg_type_name"),
                string(module, type_name),
                string(module, "air.arg_name"),
                string(module, name),
                string(module, "air.location_index"),
                md_int(module, location as i64),
                md_int(module, 1),
            ];
            module.metadata.node(fields)
        };
    let o0 = output_node(
        &mut module,
        "air.vertex_output",
        "packed_numeric_type<metal_fp8_e5m2_format, 4>",
        "codes",
        0,
    );
    let o1 = output_node(
        &mut module,
        "air.vertex_output",
        "metal_fp8_e4m3_format",
        "scale",
        1,
    );
    let o2 = output_node(&mut module, "air.vertex_output", "bfloat3", "dir", 2);
    let outputs = module
        .metadata
        .node(vec![MdRef::Item(o0), MdRef::Item(o1), MdRef::Item(o2)]);
    let layout_fields = vec![
        md_int(&mut module, 0),
        md_int(&mut module, 4),
        md_int(&mut module, 0),
        string(&mut module, "packed_numeric_type<metal_fp8_e5m2_format, 4>"),
        string(&mut module, "codes"),
        md_int(&mut module, 4),
        md_int(&mut module, 1),
        md_int(&mut module, 0),
        string(&mut module, "metal_fp8_e4m3_format"),
        string(&mut module, "scale"),
        md_int(&mut module, 8),
        md_int(&mut module, 8),
        md_int(&mut module, 0),
        string(&mut module, "bfloat3"),
        string(&mut module, "dir"),
        md_int(&mut module, 16),
        md_int(&mut module, 4),
        md_int(&mut module, 0),
        string(&mut module, "packed_numeric_type<metal_fp4_e2m1_format, 8>"),
        string(&mut module, "weights"),
    ];
    let layout_node = module.metadata.node(layout_fields);
    let arg = vec![
        md_int(&mut module, 0),
        string(&mut module, "air.buffer"),
        string(&mut module, "air.location_index"),
        md_int(&mut module, 0),
        md_int(&mut module, 1),
        string(&mut module, "air.read_write"),
        string(&mut module, "air.address_space"),
        md_int(&mut module, 1),
        string(&mut module, "air.struct_type_info"),
        MdRef::Item(layout_node),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "Encoded"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "params"),
    ];
    let arg_node = module.metadata.node(arg);
    let inputs = module.metadata.node(vec![MdRef::Item(arg_node)]);
    let fn_value = module.metadata.value(function_ptr, 0);
    let entry = module.metadata.node(vec![
        MdRef::Item(fn_value),
        MdRef::Item(outputs),
        MdRef::Item(inputs),
    ]);
    module
        .metadata
        .named
        .push(("air.vertex".to_owned(), vec![MdRef::Item(entry)]));
    let bitcode = godray_shader::metallib::air::encode(&module).expect("encoded AIR");
    (module, bitcode)
}

#[test]
fn air_metadata_and_metallib_signature_layout_packed_numeric_and_encoded_floats() {
    use godray_shader::metallib::air;
    use godray_shader::metallib::fixture::{FixtureFunctionBitcode, library_with_bitcode};
    let (module, bitcode) = encoded_air_module();
    let decoded = air::decode(&bitcode).expect("decode AIR");
    let interface = air::interface::parse(&decoded);
    let entry = interface.by_name("main").expect("main entry");
    assert_eq!(entry.outputs.len(), 3);
    assert_eq!(
        entry.outputs[0].type_name.as_deref(),
        Some("packed_numeric_type<metal_fp8_e5m2_format, 4>")
    );
    let reflection = air::interface::reflection(&decoded, "main").expect("AIR reflection");
    let layout = reflection.bindings[0]
        .layout
        .as_ref()
        .expect("buffer layout");
    let members = layout.members();
    assert_eq!(members.len(), 4);
    assert_eq!(members[0].ty.type_name(), "float8_e5m2x4");
    assert_eq!(members[1].ty.type_name(), "float8_e4m3");
    assert_eq!(members[2].ty.type_name(), "bfloat16x3");
    assert_eq!(members[3].ty.type_name(), "float4_e2m1x8");
    assert_eq!(layout.size(), 20);

    let library = library_with_bitcode(&[FixtureFunctionBitcode {
        name: "main".to_owned(),
        program: 0,
        reflection: None,
        bitcode: Some(bitcode),
    }]);
    let io = stageio::metallib(&library, "main")
        .expect("metallib stage io")
        .expect("main stage io");
    let formats: Vec<(String, u8)> = io
        .outputs
        .iter()
        .map(|column| (column.format.clone(), column.components))
        .collect();
    assert_eq!(
        formats,
        vec![
            ("float8_e5m2x4".to_owned(), 4),
            ("float8_e4m3".to_owned(), 1),
            ("bfloat16x3".to_owned(), 3),
        ]
    );
    let _ = module;
    let _ = godray_shader::ShaderStage::Vertex;
}
