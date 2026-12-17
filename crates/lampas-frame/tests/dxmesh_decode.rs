use lampas_frame::dxmesh;
use lampas_shader::dxil::meshout::{OutputMirror, SignatureSlot};
use lampas_shader::interface::{ScalarKind, ScalarType};
use lampas_shader::meshout::LeafKind;

fn scalar(kind: ScalarKind, width: u32) -> ScalarType {
    ScalarType { kind, width }
}

fn slot(
    name: &str,
    semantic_index: u32,
    system_value: u32,
    scalar: ScalarType,
    columns: u8,
    offset: u32,
) -> SignatureSlot {
    SignatureSlot {
        name: name.to_owned(),
        semantic_index,
        sig_id: semantic_index,
        row: 0,
        row_count: 1,
        start_column: 0,
        column_count: columns,
        scalar,
        system_value,
        offset,
        leaf: LeafKind::Vector {
            scalar,
            count: u32::from(columns),
        },
    }
}

fn mirror() -> OutputMirror {
    OutputMirror {
        stride: 32,
        slot: vec![
            slot("SV_Position", 0, 3, scalar(ScalarKind::Float, 32), 4, 0),
            slot("TEXCOORD", 0, 0, scalar(ScalarKind::Float, 32), 2, 16),
        ],
        uav_slot: 0,
        range_id: 1,
    }
}

fn write_vertex(bytes: &mut [u8], slot: u64, position: [f32; 4], uv: [f32; 2]) {
    let base = (slot * 32) as usize;
    for (index, value) in position.iter().enumerate() {
        bytes[base + index * 4..base + index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (index, value) in uv.iter().enumerate() {
        bytes[base + 16 + index * 4..base + 16 + index * 4 + 4]
            .copy_from_slice(&value.to_le_bytes());
    }
}

fn triangle_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 32 * 3];
    write_vertex(&mut bytes, 0, [0.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    write_vertex(&mut bytes, 1, [1.0, 0.0, 0.0, 1.0], [1.0, 0.0]);
    write_vertex(&mut bytes, 2, [0.0, 1.0, 0.0, 1.0], [0.0, 1.0]);
    bytes
}

#[test]
fn vertex_output_maps_position_system_value_to_mesh_built_in() {
    let output = dxmesh::vertex_output(&mirror());
    let position = output
        .slot
        .iter()
        .find(|slot| slot.name == "SV_Position")
        .expect("position slot");
    assert_eq!(
        position.built_in,
        Some(lampas_shader::interface::MeshBuiltIn::Position)
    );
    assert_eq!(position.offset, 0);
    let texcoord = output
        .slot
        .iter()
        .find(|slot| slot.name == "TEXCOORD")
        .expect("texcoord slot");
    assert_eq!(texcoord.offset, 16);
    assert_eq!(output.stride, 32);
}

#[test]
fn narrow_leaf_spreads_components_across_four_byte_words() {
    let mut narrow = slot("TEXCOORD", 2, 0, scalar(ScalarKind::Float, 16), 2, 16);
    narrow.leaf = LeafKind::Vector {
        scalar: scalar(ScalarKind::Float, 16),
        count: 2,
    };
    let mut mirror = mirror();
    mirror.slot.push(narrow);
    let output = dxmesh::vertex_output(&mirror);
    let half = output
        .slot
        .iter()
        .find(|slot| slot.location == Some(2))
        .expect("half slot");
    assert_eq!(half.leaf.len(), 2);
    assert_eq!(half.leaf[1].offset, 4);
}

#[test]
fn decodes_triangle_positions_and_primitive() {
    let output = dxmesh::vertex_output(&mirror());
    let mapping = dxmesh::mapping(3, 0, 0);
    let bytes = triangle_bytes();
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
    let (topology, patches) = dxmesh::export_topology(4).expect("triangle list");
    let export = lampas_frame::vsgeom::decode_export_mesh(
        &output,
        &bytes,
        &mapping,
        topology,
        false,
        &[draw],
        0,
        patches,
    )
    .expect("decoded mesh");
    assert_eq!(export.primitive.len(), 1);
    assert_eq!(export.primitive[0].vertex.len(), 3);
    assert_eq!(export.position.len(), 3);
    assert_eq!(export.position[1], [1.0, 0.0, 0.0]);
    assert_eq!(export.position[2], [0.0, 1.0, 0.0]);
}

fn mesh_layout() -> lampas_shader::dxil::msout::MeshMirrorLayout {
    lampas_shader::dxil::msout::MeshMirrorLayout {
        header_bytes: 32,
        meshlet_stride: 224,
        counts_offset: 0,
        indices_offset: 32,
        indices_bytes: 32,
        indices_per_primitive: 3,
        vertex_data_offset: 64,
        vertex_stride: 32,
        primitive_data_offset: 192,
        primitive_stride: 16,
        max_vertices: 4,
        max_primitives: 2,
        vertex_slot: vec![
            slot("SV_Position", 0, 3, scalar(ScalarKind::Float, 32), 4, 0),
            slot("TEXCOORD", 0, 0, scalar(ScalarKind::Float, 32), 2, 16),
        ],
        primitive_slot: vec![slot(
            "SV_PrimitiveID",
            0,
            10,
            scalar(ScalarKind::UnsignedInt, 32),
            1,
            0,
        )],
    }
}

fn write_f32(bytes: &mut [u8], offset: usize, value: f32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn meshlet_bytes() -> Vec<u8> {
    let layout = mesh_layout();
    let mut bytes = vec![0u8; 16 + layout.meshlet_stride as usize * 2];
    for meshlet in 0..2u64 {
        let base = layout.meshlet_offset(meshlet) as usize;
        write_u32(&mut bytes, base + layout.counts_offset as usize, 3);
        write_u32(&mut bytes, base + layout.counts_offset as usize + 4, 1);
        write_u32(&mut bytes, base + layout.indices_offset as usize, 0);
        write_u32(&mut bytes, base + layout.indices_offset as usize + 4, 1);
        write_u32(&mut bytes, base + layout.indices_offset as usize + 8, 2);
        for vertex in 0..3usize {
            let element =
                base + layout.vertex_data_offset as usize + vertex * layout.vertex_stride as usize;
            let x = meshlet as f32 * 10.0 + vertex as f32;
            write_f32(&mut bytes, element, x);
            write_f32(&mut bytes, element + 4, vertex as f32);
            write_f32(&mut bytes, element + 8, 0.0);
            write_f32(&mut bytes, element + 12, 1.0);
            write_f32(&mut bytes, element + 16, vertex as f32);
            write_f32(&mut bytes, element + 20, 0.5);
        }
        let primitive = base + layout.primitive_data_offset as usize;
        write_u32(&mut bytes, primitive, 7 + meshlet as u32);
    }
    bytes
}

#[test]
fn mesh_mirror_decodes_meshlets_vertices_indices_and_primitives() {
    let layout = mesh_layout();
    let bytes = meshlet_bytes();
    let geometry = dxmesh::decode_mesh_mirror(&layout, &bytes, 2).expect("decoded mirror");
    assert_eq!(geometry.meshlets.len(), 2);
    assert_eq!(geometry.vertex_columns.len(), 2);
    assert_eq!(geometry.primitive_columns.len(), 1);
    let first = &geometry.meshlets[0];
    assert_eq!(first.vertex_count, 3);
    assert_eq!(first.primitive_count, 1);
    assert_eq!(first.vertices.len(), 3);
    assert_eq!(first.vertices[1].values[0][0], 1.0);
    assert_eq!(first.vertices[1].values[0][1], 1.0);
    assert_eq!(first.primitives[0].indices, vec![0, 1, 2]);
    assert_eq!(first.primitives[0].values[0][0], 7.0);
    let second = &geometry.meshlets[1];
    assert_eq!(second.vertices[2].values[0][0], 12.0);
    assert_eq!(second.primitives[0].values[0][0], 8.0);
}

#[test]
fn mesh_mirror_obj_export_positions_span_meshlets() {
    let layout = mesh_layout();
    let bytes = meshlet_bytes();
    let export = dxmesh::decode_mesh_mirror_obj(&layout, &bytes, 2)
        .expect("decoded")
        .expect("positioned export");
    assert_eq!(export.position.len(), 6);
    assert_eq!(export.position[0], [0.0, 0.0, 0.0]);
    assert_eq!(export.position[3], [10.0, 0.0, 0.0]);
    assert_eq!(export.primitive.len(), 2);
    assert_eq!(export.primitive[1].vertex, vec![3, 4, 5]);
}

#[test]
fn mesh_mirror_decode_rejects_truncated_buffers() {
    let layout = mesh_layout();
    let bytes = vec![0u8; 16 + layout.meshlet_stride as usize];
    let error = dxmesh::decode_mesh_mirror(&layout, &bytes, 2).expect_err("truncated");
    assert!(matches!(
        error,
        lampas_frame::vsgeom::Error::MeshMirrorTruncated { meshlet: 1 }
    ));
}

#[test]
fn decodes_indexed_draw_with_base_vertex_and_instance_shift() {
    let output = dxmesh::vertex_output(&mirror());
    let span = 3u32;
    let vertex_base = 10u32;
    let instance_base = 2u32;
    let mut bytes = vec![0u8; 32 * 6];
    write_vertex(&mut bytes, 0, [5.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    write_vertex(&mut bytes, 1, [6.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    write_vertex(&mut bytes, 2, [7.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    write_vertex(&mut bytes, 3, [50.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    write_vertex(&mut bytes, 4, [60.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    write_vertex(&mut bytes, 5, [70.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    let mapping = dxmesh::mapping(span, vertex_base, instance_base);
    let draw = lampas_frame::vsgeom::VsDraw {
        sub: 0,
        indexed: true,
        vertex_count: 3,
        index_count: 3,
        instance_count: 2,
        first_vertex: 0,
        first_index: 0,
        vertex_offset: 4,
        first_instance: instance_base,
        index: vec![6, 7, 8],
    };
    let (topology, patches) = dxmesh::export_topology(4).expect("triangle list");
    let first = lampas_frame::vsgeom::decode_export_mesh(
        &output,
        &bytes,
        &mapping,
        topology,
        false,
        std::slice::from_ref(&draw),
        0,
        patches,
    )
    .expect("first instance mesh");
    assert_eq!(first.position[0], [5.0, 0.0, 0.0]);
    assert_eq!(first.position[1], [6.0, 0.0, 0.0]);
    assert_eq!(first.position[2], [7.0, 0.0, 0.0]);
    let second = lampas_frame::vsgeom::decode_export_mesh(
        &output,
        &bytes,
        &mapping,
        topology,
        false,
        &[draw],
        1,
        patches,
    )
    .expect("second instance mesh");
    assert_eq!(second.position[0], [50.0, 0.0, 0.0]);
    assert_eq!(second.position[2], [70.0, 0.0, 0.0]);
}
