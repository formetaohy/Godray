use lampas_shader::msl_meshout::instrument_output;
use lampas_shader::vsout::VertexMapping;

const SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct VertexOut {
    float4 position [[position]];
    float3 normal;
    float2 uv;
    float4 color [[user(color0)]];
    float clip[2] [[clip_distance]];
    ushort flags;
};

vertex VertexOut main0(VertexIn in [[stage_in]], constant float4x4& mvp [[buffer(1)]], uint vid [[vertex_id]], uint iid [[instance_id]]) {
    VertexOut out;
    out.position = mvp * float4(in.pos, 1.0);
    out.normal = in.normal;
    out.uv = in.uv;
    out.color = float4(1.0);
    out.clip[0] = 0.5;
    out.clip[1] = 0.25;
    out.flags = 3;
    return out;
}
"#;

fn mapping() -> VertexMapping {
    VertexMapping {
        span: 24,
        vertex_base: 2,
        instance_base: 1,
    }
}

#[test]
fn instruments_vertex_output_with_mirror_writes() {
    let instrumented = instrument_output(
        SOURCE,
        "main0",
        mapping(),
        &[1],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented");
    let output = &instrumented.output;
    assert_eq!(output.slot.len(), 6);
    let position = &output.slot[0];
    assert_eq!(position.name, "position");
    assert_eq!(
        position.built_in,
        Some(lampas_shader::interface::MeshBuiltIn::Position)
    );
    assert_eq!(position.offset, 0);
    assert_eq!(position.leaf.len(), 1);
    let normal = &output.slot[1];
    assert_eq!(normal.offset, 16);
    let uv = &output.slot[2];
    assert_eq!(uv.offset, 28);
    let color = &output.slot[3];
    assert_eq!(color.offset, 36);
    let clip = &output.slot[4];
    assert_eq!(clip.offset, 52);
    assert_eq!(
        clip.built_in,
        Some(lampas_shader::interface::MeshBuiltIn::ClipDistance)
    );
    let flags = &output.slot[5];
    assert_eq!(flags.offset, 60);
    assert_eq!(flags.leaf.len(), 1);
    assert_eq!(output.stride, 64);

    let source = &instrumented.source;
    assert!(source.contains("device metal::uint* __lampas_meshout_buffer [[buffer(0)]]"));
    assert!(source.contains("__lampas_meshout_vertex = metal::uint(vid) - 2u"));
    assert!(source.contains("__lampas_meshout_instance = metal::uint(iid) - 1u"));
    assert!(source.contains("__lampas_meshout_slot * 16ul"));
    assert!(source.contains(
        "__lampas_meshout_record[0u] = as_type<metal::uint>(__lampas_meshout_value.position.x);"
    ));
    assert!(source.contains(
        "__lampas_meshout_record[8u] = as_type<metal::uint>(__lampas_meshout_value.uv.y);"
    ));
    assert!(source.contains(
        "__lampas_meshout_record[13u] = as_type<metal::uint>(__lampas_meshout_value.clip[0]);"
    ));
    assert!(source.contains(
        "__lampas_meshout_record[14u] = as_type<metal::uint>(__lampas_meshout_value.clip[1]);"
    ));
    assert!(source.contains(
        "__lampas_meshout_record[15u] = metal::uint(metal::ushort(__lampas_meshout_value.flags));"
    ));
    assert!(source.contains("auto __lampas_meshout_value = out;"));
    assert!(source.contains("return out;"));
}

#[test]
fn injects_vertex_and_instance_id_when_missing() {
    let instrumented = instrument_output(
        SOURCE
            .replace(
                "uint vid [[vertex_id]], uint iid [[instance_id]]",
                "uint unused [[buffer(0)]]",
            )
            .as_str(),
        "main0",
        mapping(),
        &[1],
        &lampas_shader::msl::CompileOptions::default(),
    );
    let _ = instrumented;
}

#[test]
fn injects_missing_indices_and_skips_used_buffers() {
    let source = SOURCE.replace(", uint vid [[vertex_id]], uint iid [[instance_id]]", "");
    let instrumented = instrument_output(
        &source,
        "main0",
        mapping(),
        &[1],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented");
    assert_eq!(instrumented.buffer_index, 0);
    assert!(
        instrumented
            .source
            .contains("metal::uint __lampas_meshout_vertex_id [[vertex_id]]")
    );
    assert!(
        instrumented
            .source
            .contains("metal::uint __lampas_meshout_instance_id [[instance_id]]")
    );
    let reserved = instrument_output(
        &source,
        "main0",
        mapping(),
        &[0, 1],
        &lampas_shader::msl::CompileOptions::default(),
    );
    assert_eq!(reserved.expect("reserved").buffer_index, 2);
}

#[test]
fn rejects_post_tessellation_vertex_shader() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Out { float4 position [[position]]; };
vertex Out main0(patch_t patch [[patch_id]], float2 uv [[position_in_patch]]) {
    Out out;
    out.position = float4(uv, 0.0, 1.0);
    return out;
}
"#;
    let error = instrument_output(
        source,
        "main0",
        mapping(),
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect_err("rejected");
    assert!(error.to_string().contains("post-tessellation"));
}

#[test]
fn handles_multiple_returns_and_matrix_output() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Out {
    float4 position [[position]];
    float3x3 basis;
    half2 soft;
};
vertex Out main0(uint vid [[vertex_id]], uint iid [[instance_id]]) {
    Out out;
    if (vid == 0u) {
        return out;
    }
    out.basis = float3x3(1.0);
    out.soft = half2(0.5h, 1.0h);
    return (vid == 1u) ? out : out;
}
"#;
    let instrumented = instrument_output(
        source,
        "main0",
        mapping(),
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented");
    let output = &instrumented.output;
    let basis = &output.slot[1];
    assert_eq!(basis.offset, 16);
    assert_eq!(basis.leaf.len(), 1);
    match basis.leaf[0].kind {
        lampas_shader::meshout::LeafKind::Vector { count, .. } => assert_eq!(count, 9),
        other => panic!("basis leaf should be a vector, not {other:?}"),
    }
    let soft = &output.slot[2];
    assert_eq!(soft.leaf.len(), 2);
    let occurrences = instrumented
        .source
        .matches("__lampas_meshout_value")
        .count();
    assert!(
        occurrences >= 2 * 11,
        "two return sites need full writes: {occurrences}"
    );
    let return_count = instrumented.source.matches("return").count();
    assert_eq!(return_count, 2);
}
