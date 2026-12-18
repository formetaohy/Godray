use lampas_shader::msl::meshshading::{instrument_mesh_output, instrument_object_output};
use lampas_shader::{LeafKind, ScalarKind, ScalarType, Topology};

fn mesh_source() -> &'static str {
    r#"
#include <metal_stdlib>
using namespace metal;
struct VertexData {
    float4 position [[position]];
    float2 uv;
};
struct PrimitiveData {
    float4 color;
    uint primitive_id [[primitive_id]];
    bool culled [[primitive_culled]];
};
using triangle_mesh_t = metal::mesh<VertexData, PrimitiveData, 4, 2, metal::topology::triangle>;
[[mesh]]
void meshMain(
    triangle_mesh_t output,
    uint tid [[thread_index_in_threadgroup]],
    uint3 grid_pos [[threadgroup_position_in_grid]],
    constant float* table [[buffer(2)]]
) {
    if (tid < 4u) {
        VertexData vertex;
        vertex.position = float4(table[tid], 1.0, 2.0, 1.0);
        vertex.uv = float2(0.5, 0.25);
        output.set_vertex(tid, vertex);
    }
    if (tid < 6u) {
        output.set_index(tid, tid);
    }
    if (tid < 2u) {
        PrimitiveData primitive;
        primitive.color = float4(1.0, 0.0, 0.0, 1.0);
        primitive.primitive_id = tid;
        primitive.culled = false;
        output.set_primitive(tid, primitive);
    }
    if (tid == 0u) {
        output.set_vertex_count(4u);
        output.set_primitive_count(2u);
    }
}
"#
}

fn object_source() -> &'static str {
    r#"
#include <metal_stdlib>
using namespace metal;
struct Payload {
    uint meshlet;
    float3 direction;
};
[[object]]
void objectMain(
    object_data Payload& payload [[payload]],
    mesh_grid_properties grid,
    uint tid [[thread_index_in_threadgroup]]
) {
    payload.meshlet = tid;
    payload.direction = float3(1.0, 0.0, 0.0);
    if (tid == 0u) {
        grid.set_threadgroups_per_grid(uint3(4u, 1u, 1u));
    }
}
"#
}

#[test]
fn mesh_output_instrumentation_injects_prelude_and_mirrors() {
    let result = instrument_mesh_output(
        mesh_source(),
        "meshMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(
        result
            .source
            .contains("device metal::uchar* __lampas_mesh_buffer [[buffer(0)]]"),
        "{}",
        result.source
    );
    assert!(
        result.source.contains("[[threadgroups_per_grid]]"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("(grid_pos.z * __lampas_mesh_grid_dim.y + grid_pos.y) * __lampas_mesh_grid_dim.x + grid_pos.x"),
        "{}",
        result.source
    );
    assert!(
        result.source.contains("output.set_vertex(tid, vertex);"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("as_type<metal::uint>((float)(__lampas_value"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_bits15 = (metal::uint)(4u);"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_bits16 = (metal::uint)(2u);"),
        "{}",
        result.source
    );
}

#[test]
fn mesh_output_layout_matches_template() {
    let result = instrument_mesh_output(
        mesh_source(),
        "meshMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    let output = &result.output;
    assert_eq!(output.max_vertices, 4);
    assert_eq!(output.max_primitives, 2);
    assert_eq!(output.indices_per_primitive, 3);
    assert_eq!(output.indices_offset, 32);
    assert!(output.indices_bytes >= 24);
    let position = output
        .vertex_slot
        .iter()
        .find(|slot| slot.name == "position")
        .expect("position slot");
    assert_eq!(
        position.built_in,
        Some(lampas_shader::MeshBuiltIn::Position)
    );
    assert_eq!(position.array_length, 4);
    assert!(position.stride >= 16);
    assert_eq!(position.leaf.len(), 1);
    assert!(matches!(
        position.leaf[0].kind,
        LeafKind::Vector { count: 4, .. }
    ));
    let uv = output
        .vertex_slot
        .iter()
        .find(|slot| slot.name == "uv")
        .expect("uv slot");
    assert!(matches!(uv.leaf[0].kind, LeafKind::Vector { count: 2, .. }));
    let index = output.index_slot.as_ref().expect("index slot");
    assert_eq!(
        index.built_in,
        Some(lampas_shader::MeshBuiltIn::PrimitiveTriangleIndices)
    );
    assert_eq!(index.leaf.len(), 1);
    assert!(matches!(
        index.leaf[0].kind,
        LeafKind::Vector { count: 3, .. }
    ));
    assert_eq!(index.array_length, 2);
    let culled = output
        .primitive_slot
        .iter()
        .find(|slot| slot.name == "culled")
        .expect("culled slot");
    assert_eq!(
        culled.built_in,
        Some(lampas_shader::MeshBuiltIn::CullPrimitive)
    );
    assert_eq!(
        culled.leaf[0].kind.scalar(),
        ScalarType {
            kind: ScalarKind::Bool,
            width: 8,
        }
    );
    assert!(output.meshlet_stride >= output.primitive_data_offset);
    assert_eq!(output.meshlet_stride % 16, 0);
}

#[test]
fn mesh_output_mirrors_index_corner_addressing() {
    let result = instrument_mesh_output(
        mesh_source(),
        "meshMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(
        result
            .source
            .contains("/ 3u) * 16u + ((metal::uint(tid)) % 3u) * 4u"),
        "{}",
        result.source
    );
}

#[test]
fn mesh_output_respects_reserved_buffers() {
    let result = instrument_mesh_output(
        mesh_source(),
        "meshMain",
        &[0, 1, 3],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(
        !result
            .source
            .contains("device metal::uchar* __lampas_mesh_buffer [[buffer(0)]]")
    );
    assert!(
        result
            .source
            .contains("device metal::uchar* __lampas_mesh_buffer [[buffer(4)]]"),
        "{}",
        result.source
    );
}

#[test]
fn mesh_output_rejects_missing_mesh_param() {
    let source = r#"
#include <metal_stdlib>
[[mesh]]
void meshMain(uint tid [[thread_index_in_threadgroup]]) {
}
"#;
    let error = instrument_mesh_output(
        source,
        "meshMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("metal::mesh"), "{error}");
}

#[test]
fn mesh_output_rejects_escaping_mesh_object() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct VertexData {
    float4 position [[position]];
};
struct PrimitiveData {
    float4 color;
};
using triangle_mesh_t = metal::mesh<VertexData, PrimitiveData, 4, 2, metal::topology::triangle>;
void helper(triangle_mesh_t mesh) {
    mesh.set_vertex_count(1u);
}
[[mesh]]
void meshMain(triangle_mesh_t output, uint tid [[thread_index_in_threadgroup]]) {
    helper(output);
}
"#;
    let error = instrument_mesh_output(
        source,
        "meshMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("escape"), "{error}");
}

#[test]
fn mesh_output_line_topology_uses_two_corners() {
    let source = mesh_source().replace("metal::topology::triangle", "metal::topology::line");
    let result = instrument_mesh_output(
        &source,
        "meshMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(result.output.indices_per_primitive, 2);
    assert_eq!(
        result
            .output
            .index_slot
            .as_ref()
            .expect("index slot")
            .built_in,
        Some(lampas_shader::MeshBuiltIn::PrimitiveLineIndices)
    );
    let _ = Topology::Line;
}

#[test]
fn object_output_instrumentation_mirrors_payload_and_grid() {
    let result = instrument_object_output(
        object_source(),
        "objectMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(
        result
            .source
            .contains("device metal::uchar* __lampas_mesh_buffer [[buffer(0)]]"),
        "{}",
        result.source
    );
    assert!(
        result.source.contains("metal::uint3 __lampas_grid"),
        "{}",
        result.source
    );
    assert!(
        result.source.contains("metal::ulong __lampas_bits"),
        "{}",
        result.source
    );
    assert!(
        result.source.contains("threadgroups_per_grid"),
        "{}",
        result.source
    );
    let output = &result.output;
    assert_eq!(output.counts_offset, 0);
    assert_eq!(output.payload_offset, 32);
    assert!(output.payload_bytes >= 16);
    assert_eq!(output.payload_leaf.len(), 2);
    assert_eq!(output.slot_stride % 16, 0);
}

#[test]
fn object_output_rejects_missing_grid_size_call() {
    let source = object_source().replace("grid.set_threadgroups_per_grid(uint3(4u, 1u, 1u));", "");
    let error = instrument_object_output(
        &source,
        "objectMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("set_threadgroups_per_grid"),
        "{error}"
    );
}

#[test]
fn object_output_rejects_indexed_payload_write() {
    let source = object_source().replace("payload.meshlet = tid;", "payload[0].meshlet = tid;");
    let error = instrument_object_output(
        &source,
        "objectMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("indexed"), "{error}");
}
