use lampas_shader::reflect::ShaderStage;
use lampas_shader::stageio;
use rspirv::spirv::{Decoration, Op};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 200, 0];
const STORAGE_INPUT: u32 = 1;
const STORAGE_OUTPUT: u32 = 3;

fn inst(op: Op, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | op as u32];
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

fn name(target: u32, text: &str) -> Vec<u32> {
    let mut operands = vec![target];
    operands.extend(pack_name(text));
    inst(Op::Name, &operands)
}

fn vertex_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[1]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![0, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[11, 13, 15, 17]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(name(11, "inPos"));
    words.extend(name(13, "outColor"));
    words.extend(name(15, "gl_PerVertex"));
    words.extend(name(17, "gl_VertexIndex"));
    words.extend(inst(Op::Decorate, &[11, Decoration::Location as u32, 0]));
    words.extend(inst(Op::Decorate, &[13, Decoration::Location as u32, 0]));
    words.extend(inst(Op::Decorate, &[13, Decoration::Flat as u32]));
    words.extend(inst(
        Op::Decorate,
        &[
            17,
            Decoration::BuiltIn as u32,
            rspirv::spirv::BuiltIn::VertexIndex as u32,
        ],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[
            9,
            0,
            Decoration::BuiltIn as u32,
            rspirv::spirv::BuiltIn::Position as u32,
        ],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[
            9,
            1,
            Decoration::BuiltIn as u32,
            rspirv::spirv::BuiltIn::PointSize as u32,
        ],
    ));
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypeVector, &[4, 3, 3]));
    words.extend(inst(Op::TypeVector, &[5, 3, 4]));
    words.extend(inst(Op::TypeInt, &[6, 32, 0]));
    words.extend(inst(Op::TypeStruct, &[9, 5, 3]));
    words.extend(inst(Op::TypePointer, &[10, STORAGE_INPUT, 4]));
    words.extend(inst(Op::Variable, &[10, 11, STORAGE_INPUT]));
    words.extend(inst(Op::TypePointer, &[12, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Variable, &[12, 13, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[14, STORAGE_OUTPUT, 9]));
    words.extend(inst(Op::Variable, &[14, 15, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[16, STORAGE_INPUT, 6]));
    words.extend(inst(Op::Variable, &[16, 17, STORAGE_INPUT]));
    words
}

#[test]
fn spirv_stage_io_flattens_structs_arrays_and_builtins() {
    let io = stageio::spirv(&vertex_module(), ShaderStage::Vertex, Some("main"))
        .expect("vertex stage io");
    assert_eq!(io.inputs.len(), 2);
    assert_eq!(io.inputs[0].name, "inPos");
    assert_eq!(io.inputs[0].location, Some(0));
    assert_eq!(io.inputs[0].format, "float3");
    assert_eq!(io.inputs[0].components, 3);
    assert_eq!(io.inputs[1].name, "gl_VertexIndex");
    assert_eq!(io.inputs[1].builtin.as_deref(), Some("VertexIndex"));
    assert_eq!(io.inputs[1].format, "uint");
    assert_eq!(io.outputs.len(), 3);
    assert_eq!(io.outputs[0].name, "outColor");
    assert_eq!(io.outputs[0].location, Some(0));
    assert_eq!(io.outputs[0].format, "float4");
    assert!(io.outputs[0].flat);
    assert_eq!(io.outputs[1].name, "gl_PerVertex.Position");
    assert_eq!(io.outputs[1].builtin.as_deref(), Some("Position"));
    assert_eq!(io.outputs[2].builtin.as_deref(), Some("PointSize"));
}

#[test]
fn msl_stage_io_reads_stage_in_returns_mesh_and_payload() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct VIn {
    float3 pos [[attribute(0)]];
};
struct VOut {
    float4 position [[position]];
    float2 uv [[user(locn1)]];
    flat uint id [[flat]];
};
vertex VOut vs(VIn in [[stage_in]], uint vid [[vertex_id]]) {
    VOut out;
    out.position = float4(in.pos, 1.0);
    out.uv = float2(0.0);
    out.id = vid;
    return out;
}
"#;
    let io = stageio::msl(source, "vs", &Default::default())
        .expect("msl stage io")
        .expect("entry exists");
    assert_eq!(io.inputs.len(), 2);
    assert_eq!(io.inputs[0].name, "pos");
    assert_eq!(io.inputs[0].location, Some(0));
    assert_eq!(io.inputs[0].format, "float3");
    assert_eq!(io.inputs[1].builtin.as_deref(), Some("VertexId"));
    assert_eq!(io.outputs.len(), 3);
    assert_eq!(io.outputs[0].builtin.as_deref(), Some("Position"));
    assert_eq!(io.outputs[0].format, "float4");
    assert_eq!(io.outputs[1].name, "uv");
    assert_eq!(io.outputs[1].format, "float2");
    assert!(io.outputs[2].flat);

    let mesh = r#"
#include <metal_stdlib>
using namespace metal;
struct VertexData {
    float4 position [[position]];
    float2 uv;
};
struct PrimitiveData {
    uint primitive_id [[primitive_id]];
    bool culled [[primitive_culled]];
};
using triangle_mesh_t = metal::mesh<VertexData, PrimitiveData, 4, 2, metal::topology::triangle>;
[[mesh]]
void meshMain(triangle_mesh_t output, uint tid [[thread_index_in_threadgroup]]) {
}
[[object]]
void objectMain(object_data PrimitiveData& payload [[payload]]) {
}
"#;
    let io = stageio::msl(mesh, "meshMain", &Default::default())
        .expect("mesh io")
        .expect("mesh entry");
    assert_eq!(io.outputs.len(), 4);
    assert_eq!(io.outputs[0].builtin.as_deref(), Some("Position"));
    assert!(!io.outputs[0].per_primitive);
    assert_eq!(io.outputs[2].name, "primitive_id");
    assert!(io.outputs[2].per_primitive);
    assert_eq!(io.outputs[3].builtin.as_deref(), Some("CullPrimitive"));
    assert!(io.outputs[3].per_primitive);
    let object = stageio::msl(mesh, "objectMain", &Default::default())
        .expect("object io")
        .expect("object entry");
    assert_eq!(object.outputs.len(), 2);
    assert_eq!(object.outputs[0].name, "primitive_id");
    assert_eq!(object.outputs[1].name, "culled");
}

#[test]
fn dxbc_and_dxil_signatures_become_columns() {
    let dxbc = include_bytes!("fixtures/d3d_geometry_probe_vs.cso");
    let io = stageio::dxbc(dxbc).expect("dxbc io");
    assert!(
        io.inputs
            .iter()
            .any(|column| column.builtin.as_deref() == Some("VertexId")),
        "{:?}",
        io.inputs
    );
    let position = io
        .outputs
        .iter()
        .find(|column| column.builtin.as_deref() == Some("Position"))
        .expect("position output");
    assert_eq!(position.components, 4);
    let color = io
        .outputs
        .iter()
        .find(|column| column.name == "COLOR")
        .expect("color output");
    assert_eq!(color.location, Some(0));
    assert_eq!(color.format, "float4");

    let dxil = include_bytes!("fixtures/vs60.dxil");
    let io = stageio::dxil(dxil, ShaderStage::Vertex).expect("dxil vertex io");
    assert!(
        io.outputs
            .iter()
            .any(|column| column.builtin.as_deref() == Some("Position")),
        "{:?}",
        io.outputs
    );
    let io = stageio::dxil(include_bytes!("fixtures/ms65.dxil"), ShaderStage::Mesh)
        .expect("dxil mesh io");
    assert!(
        io.outputs
            .iter()
            .any(|column| column.builtin.as_deref() == Some("Position")),
        "{:?}",
        io.outputs
    );
    assert!(
        io.outputs.iter().any(|column| column.per_primitive),
        "{:?}",
        io.outputs
    );
    let hs = stageio::dxil(
        include_bytes!("fixtures/hs60.dxil"),
        ShaderStage::TessellationControl,
    )
    .expect("dxil hull io");
    assert!(!hs.inputs.is_empty());
    assert!(
        hs.outputs.iter().any(|column| column.patch),
        "{:?}",
        hs.outputs
    );
}
