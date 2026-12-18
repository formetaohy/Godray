use lampas_shader::msl_meshout::instrument_output;
use lampas_shader::vsout::VertexMapping;

const SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;
struct VertexOut {
    float4 position [[position]];
    float2 uv;
};
vertex VertexOut vs(uint vid [[vertex_id]]) {
    VertexOut out;
    out.position = float4(float(vid), 1.0, 0.0, 1.0);
    out.uv = float2(0.5, 0.25);
    return out;
}
"#;

fn write_f32(bytes: &mut [u8], offset: usize, value: f32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn msl_mirror_layout_decodes_positions() {
    let mapping = VertexMapping {
        span: 3,
        vertex_base: 0,
        instance_base: 0,
    };
    let instrumented = instrument_output(
        SOURCE,
        "vs",
        mapping,
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented");
    let output = &instrumented.output;
    assert_eq!(output.stride, 32);
    let mut bytes = vec![0u8; output.stride as usize * 3];
    for vertex in 0..3u32 {
        let base = vertex as usize * output.stride as usize;
        write_f32(&mut bytes, base, vertex as f32);
        write_f32(&mut bytes, base + 4, 1.0);
        write_f32(&mut bytes, base + 12, 1.0);
        write_f32(&mut bytes, base + 16, 0.5);
        write_f32(&mut bytes, base + 20, 0.25);
    }
    let draw = lampas_frame::vsgeom::VsDraw {
        sub: 0,
        indexed: false,
        vertex_count: 3,
        index_count: 0,
        instance_count: 1,
        first_vertex: 0,
        first_index: 0,
        vertex_offset: 0,
        first_instance: 0,
        index: Vec::new(),
    };
    let export = lampas_frame::vsgeom::decode_export_mesh(
        output,
        &bytes,
        &mapping,
        lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_LIST,
        false,
        &[draw],
        0,
        0,
    )
    .expect("decoded");
    assert_eq!(export.position.len(), 3);
    assert_eq!(export.position[0], [0.0, 1.0, 0.0]);
    assert_eq!(export.position[1], [1.0, 1.0, 0.0]);
    assert_eq!(export.position[2], [2.0, 1.0, 0.0]);
    assert_eq!(export.primitive.len(), 1);
    assert_eq!(export.primitive[0].vertex, vec![0, 1, 2]);
    assert_eq!(export.uv.len(), 3);
    assert_eq!(export.uv[0], [0.5, 0.25]);
}

#[test]
fn msl_mirror_layout_maps_instances_and_vertex_base() {
    let mapping = VertexMapping {
        span: 2,
        vertex_base: 4,
        instance_base: 0,
    };
    let instrumented = instrument_output(
        SOURCE,
        "vs",
        mapping,
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented");
    let output = &instrumented.output;
    let mut bytes = vec![0u8; output.stride as usize * 4];
    for slot in 0..4u32 {
        let base = slot as usize * output.stride as usize;
        write_f32(&mut bytes, base, slot as f32);
        write_f32(&mut bytes, base + 4, 1.0);
        write_f32(&mut bytes, base + 12, 1.0);
    }
    let draw = lampas_frame::vsgeom::VsDraw {
        sub: 0,
        indexed: false,
        vertex_count: 2,
        index_count: 0,
        instance_count: 2,
        first_vertex: 4,
        first_index: 0,
        vertex_offset: 0,
        first_instance: 0,
        index: Vec::new(),
    };
    let export = lampas_frame::vsgeom::decode_export_mesh(
        output,
        &bytes,
        &mapping,
        lampas_frame::vsgeom::TOPOLOGY_LINE_LIST,
        false,
        &[draw],
        1,
        0,
    )
    .expect("decoded");
    assert_eq!(export.position.len(), 2);
    assert_eq!(export.position[0][0], 2.0);
    assert_eq!(export.position[1][0], 3.0);
}
