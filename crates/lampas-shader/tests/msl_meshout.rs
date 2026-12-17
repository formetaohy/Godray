use lampas_shader::msl::meshout::instrument_vertex_output;
use lampas_shader::vsout::VertexMapping;
use lampas_shader::{LeafKind, ScalarKind, ScalarType};

fn mapping() -> VertexMapping {
    VertexMapping {
        span: 64,
        vertex_base: 8,
        instance_base: 2,
    }
}

fn simple_source() -> &'static str {
    r#"
#include <metal_stdlib>
using namespace metal;
struct VertexOut {
    float4 position [[position]];
    float2 uv;
    uint layer [[render_target_array_index]];
};
vertex VertexOut shade(uint vid [[vertex_id]], uint iid [[instance_id]], constant float4x4 &mat [[buffer(1)]]) {
    VertexOut out;
    out.position = mat * float4(1.0, 2.0, 3.0, 1.0);
    out.uv = float2(0.5, 0.25);
    out.layer = 2u;
    return out;
}
"#
}

#[test]
fn vertex_output_mirror_injects_buffer_prelude_and_return_wrapper() {
    let result = instrument_vertex_output(simple_source(), "shade", &mapping(), &[]).unwrap();
    assert_eq!(result.buffer_index, 0);
    assert!(
        result
            .source
            .contains("device metal::uint* __lampas_mesh_buffer [[buffer(0)]]"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_mesh_rel_vertex = metal::uint(vid) - 8u;"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_mesh_rel_instance = metal::uint(iid) - 2u;"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("(__lampas_mesh_rel_instance * 64u + __lampas_mesh_rel_vertex)"),
        "{}",
        result.source
    );
    assert!(
        result.source.contains("VertexOut __lampas_mesh_out = out;"),
        "{}",
        result.source
    );
    assert!(
        result.source.contains("return __lampas_mesh_out;"),
        "{}",
        result.source
    );
    assert!(!result.source.contains("return out;"), "{}", result.source);
    assert!(
        result
            .source
            .contains("as_type<metal::uint>((float)(__lampas_mesh_out.position.x))"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("(metal::uint)(__lampas_mesh_out.layer)"),
        "{}",
        result.source
    );
}

#[test]
fn vertex_output_layout_positions_uv_and_layer() {
    let result = instrument_vertex_output(simple_source(), "shade", &mapping(), &[]).unwrap();
    let output = &result.output;
    assert_eq!(output.slot.len(), 3);
    let position = &output.slot[0];
    assert_eq!(position.name, "position");
    assert_eq!(position.offset, 0);
    assert_eq!(position.leaf.len(), 4);
    for (index, leaf) in position.leaf.iter().enumerate() {
        assert_eq!(leaf.offset, index as u32 * 4);
        assert_eq!(
            leaf.kind,
            LeafKind::Scalar(ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            })
        );
    }
    assert_eq!(
        position.built_in,
        Some(lampas_shader::MeshBuiltIn::Position)
    );
    let uv = &output.slot[1];
    assert_eq!(uv.name, "uv");
    assert_eq!(uv.offset, 16);
    assert_eq!(uv.leaf.len(), 2);
    let layer = &output.slot[2];
    assert_eq!(layer.name, "layer");
    assert_eq!(layer.offset, 24);
    assert_eq!(layer.built_in, Some(lampas_shader::MeshBuiltIn::Layer));
    assert_eq!(output.stride, 32);
}

#[test]
fn vertex_output_mirror_handles_matrices_arrays_and_wide_scalars() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Inner {
    half weight;
    bool flag;
};
struct VertexOut {
    float4 position [[position]];
    float4x4 transform;
    float weights[3];
    Inner detail;
    long serial;
};
vertex VertexOut shade(uint vid [[vertex_id]], constant float4 &base [[buffer(4)]]) {
    VertexOut out;
    out.position = base;
    out.transform = float4x4(1.0);
    out.weights[0] = 1.0;
    out.detail.weight = 0.5h;
    out.detail.flag = true;
    out.serial = 7;
    if (vid > 3) {
        return out;
    }
    return out;
}
"#;
    let result = instrument_vertex_output(source, "shade", &mapping(), &[]).unwrap();
    let output = &result.output;
    assert_eq!(output.slot.len(), 5);
    assert_eq!(output.slot[1].name, "transform");
    assert_eq!(output.slot[1].leaf.len(), 16);
    assert_eq!(output.slot[2].name, "weights");
    assert_eq!(output.slot[2].leaf.len(), 3);
    assert_eq!(output.slot[3].name, "detail");
    assert_eq!(output.slot[3].leaf.len(), 2);
    assert_eq!(output.slot[4].name, "serial");
    let serial_leaf = &output.slot[4].leaf[0];
    assert_eq!(
        serial_leaf.kind,
        LeafKind::Scalar(ScalarType {
            kind: ScalarKind::SignedInt,
            width: 64,
        })
    );
    assert!(
        result.source.contains("__lampas_mesh_out.transform[3][3]"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("as_type<metal::ushort>((half)(__lampas_mesh_out.detail.weight))"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("((__lampas_mesh_out.detail.flag) ? 1u : 0u)"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("(metal::ulong)((long)(__lampas_mesh_out.serial))"),
        "{}",
        result.source
    );
    assert_eq!(
        result.source.matches("return __lampas_mesh_out;").count(),
        2,
        "{}",
        result.source
    );
    assert_eq!(result.buffer_index, 0);
}

#[test]
fn vertex_output_adds_missing_builtin_params() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct VertexOut {
    float4 position [[position]];
};
vertex VertexOut shade(constant float4 &base [[buffer(2)]]) {
    VertexOut out;
    out.position = base;
    return out;
}
"#;
    let result = instrument_vertex_output(source, "shade", &mapping(), &[]).unwrap();
    assert_eq!(result.buffer_index, 0);
    assert!(
        result
            .source
            .contains("metal::uint __lampas_mesh_vertex_id [[vertex_id]]"),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_mesh_instance_id [[instance_id]]"),
        "{}",
        result.source
    );
}

#[test]
fn vertex_output_skips_used_buffer_indices() {
    let result = instrument_vertex_output(simple_source(), "shade", &mapping(), &[]).unwrap();
    assert_eq!(result.buffer_index, 0);
    let reserved = instrument_vertex_output(simple_source(), "shade", &mapping(), &[0, 2]).unwrap();
    assert_eq!(reserved.buffer_index, 2 + 1);
    let source = simple_source().replace("[[buffer(1)]]", "[[buffer(0)]]");
    let used = instrument_vertex_output(&source, "shade", &mapping(), &[]).unwrap();
    assert_eq!(used.buffer_index, 1);
}

#[test]
fn vertex_output_rejects_void_and_missing_functions() {
    let void_source = r#"
#include <metal_stdlib>
using namespace metal;
vertex void shade() {
}
"#;
    let error = instrument_vertex_output(void_source, "shade", &mapping(), &[]).unwrap_err();
    assert!(
        format!("{error}").contains("no resolvable return type")
            || format!("{error}").contains("void")
    );
    let error = instrument_vertex_output(simple_source(), "missing", &mapping(), &[]).unwrap_err();
    assert!(format!("{error}").contains("missing"));
}
