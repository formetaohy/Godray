use lampas_frame::meshgeom::decode_mesh;
use lampas_shader::msl::meshshading::instrument_mesh_output;

fn mesh_source() -> &'static str {
    r#"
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
    if (tid < 4u) {
        VertexData vertex;
        vertex.position = float4(1.0, 2.0, 3.0, 1.0);
        vertex.uv = float2(0.5, 0.25);
        output.set_vertex(tid, vertex);
    }
    if (tid < 6u) {
        output.set_index(tid, tid);
    }
    if (tid < 2u) {
        PrimitiveData primitive;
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

fn write_f32(buffer: &mut [u8], byte: usize, value: f32) {
    buffer[byte..byte + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(buffer: &mut [u8], byte: usize, value: u32) {
    buffer[byte..byte + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn msl_mesh_mirror_layout_decodes_vertices_primitives_and_indices() {
    let instrumented = instrument_mesh_output(
        mesh_source(),
        "meshMain",
        &[],
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    let output = &instrumented.output;
    let meshlets = 2u64;
    let mut bytes = vec![0u8; output.meshlet_stride as usize * meshlets as usize];
    for meshlet in 0..meshlets {
        let base = output.meshlet_offset(meshlet) as usize;
        write_u32(&mut bytes, base + output.counts_offset as usize, 4);
        write_u32(&mut bytes, base + output.counts_offset as usize + 4, 2);
        let index_slot = output.index_slot.as_ref().expect("index slot");
        for primitive in 0..2u32 {
            for corner in 0..3u32 {
                let byte = base
                    + index_slot.offset as usize
                    + primitive as usize * index_slot.stride as usize
                    + corner as usize * 4;
                write_u32(&mut bytes, byte, (primitive * 3 + corner) % 4);
            }
        }
        let position = output
            .vertex_slot
            .iter()
            .find(|slot| slot.name == "position")
            .expect("position slot");
        let uv = output
            .vertex_slot
            .iter()
            .find(|slot| slot.name == "uv")
            .expect("uv slot");
        for vertex in 0..4u32 {
            let pos_base =
                base + position.offset as usize + vertex as usize * position.stride as usize;
            write_f32(&mut bytes, pos_base, vertex as f32);
            write_f32(&mut bytes, pos_base + 4, 2.0);
            write_f32(&mut bytes, pos_base + 8, 3.0);
            write_f32(&mut bytes, pos_base + 12, 1.0);
            let uv_base = base + uv.offset as usize + vertex as usize * uv.stride as usize;
            write_f32(&mut bytes, uv_base, 0.5);
            write_f32(&mut bytes, uv_base + 4, 0.25);
        }
        let culled = output
            .primitive_slot
            .iter()
            .find(|slot| slot.name == "culled")
            .expect("culled slot");
        for primitive in 0..2u32 {
            let byte = base + culled.offset as usize + primitive as usize * culled.stride as usize;
            write_u32(&mut bytes, byte, 0);
        }
    }
    let geometry = decode_mesh(output, &bytes, meshlets).expect("decode");
    assert_eq!(geometry.meshlets.len(), 2);
    let first = &geometry.meshlets[0];
    assert_eq!(first.vertex_count, 4);
    assert_eq!(first.primitive_count, 2);
    assert_eq!(first.vertices.len(), 4);
    assert_eq!(first.primitives.len(), 2);
    let position_column = geometry
        .vertex_columns
        .iter()
        .position(|column| column.built_in.as_deref() == Some("Position"))
        .expect("position column");
    assert_eq!(first.vertices[1].values[position_column][0], 1.0);
    assert_eq!(first.vertices[2].values[position_column][0], 2.0);
    let uv_column = geometry
        .vertex_columns
        .iter()
        .position(|column| column.name == "uv")
        .expect("uv column");
    assert_eq!(first.vertices[0].values[uv_column][0], 0.5);
    assert_eq!(first.vertices[0].values[uv_column][1], 0.25);
    assert_eq!(first.primitives[0].indices, vec![0, 1, 2]);
    assert_eq!(first.primitives[1].indices, vec![3, 0, 1]);
    let export = lampas_frame::meshgeom::decode_export_mesh(&geometry).expect("export mesh");
    assert_eq!(export.primitive.len(), 4);
    assert_eq!(export.position.len(), 8);
    assert!(!first.primitives[0].culled);
    assert!(!first.primitives[1].culled);
}
