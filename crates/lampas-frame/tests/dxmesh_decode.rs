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
