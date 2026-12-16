use lampas_frame::streamgeom::{StreamTopology, decode_stream_mesh, stream_vertex_output};
use lampas_shader::dxbc::signature::{
    ComponentKind, Signature, SignatureParameter, stream_output_layout,
};

fn signature() -> Signature {
    Signature {
        parameter: vec![
            SignatureParameter {
                semantic: "SV_Position".to_owned(),
                index: 0,
                system_value: 1,
                component: ComponentKind::Float,
                register: 0,
                mask: 0x0f,
                written_mask: 0x0f,
                stream: 0,
            },
            SignatureParameter {
                semantic: "NORMAL".to_owned(),
                index: 0,
                system_value: 0,
                component: ComponentKind::Float,
                register: 1,
                mask: 0x07,
                written_mask: 0x07,
                stream: 0,
            },
            SignatureParameter {
                semantic: "TEXCOORD".to_owned(),
                index: 0,
                system_value: 0,
                component: ComponentKind::Float,
                register: 2,
                mask: 0x03,
                written_mask: 0x03,
                stream: 0,
            },
        ],
    }
}

fn vertex_row(position: [f32; 4], normal: [f32; 3], uv: [f32; 2]) -> Vec<u8> {
    let mut row = Vec::new();
    for value in position {
        row.extend_from_slice(&value.to_le_bytes());
    }
    for value in normal {
        row.extend_from_slice(&value.to_le_bytes());
    }
    for value in uv {
        row.extend_from_slice(&value.to_le_bytes());
    }
    row
}

#[test]
fn decodes_triangle_stream_into_export_mesh() {
    let signature = signature();
    let layout = stream_output_layout(&signature).expect("layout");
    assert_eq!(layout.stride, 36);
    let output = stream_vertex_output(&signature, &layout);
    let mut bytes = Vec::new();
    for row in [
        ([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
        ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
        ([0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
    ] {
        bytes.extend_from_slice(&vertex_row(row.0, row.1, row.2));
    }
    let mesh = decode_stream_mesh(&output, &bytes, 3, StreamTopology::TriangleList, 3, 1, 0)
        .expect("mesh decodes");
    assert_eq!(mesh.position.len(), 3);
    assert_eq!(mesh.primitive.len(), 1);
    assert_eq!(mesh.position[0], [0.0, 0.0, 0.0]);
    assert_eq!(mesh.position[1], [1.0, 0.0, 0.0]);
    assert_eq!(mesh.normal.len(), 3);
    assert_eq!(mesh.uv.len(), 3);
    assert_eq!(mesh.uv[2], [0.0, 1.0]);
}

#[test]
fn splits_instances_by_exact_vertex_counts() {
    let signature = signature();
    let layout = stream_output_layout(&signature).expect("layout");
    let output = stream_vertex_output(&signature, &layout);
    let mut bytes = Vec::new();
    for instance in 0..2 {
        for corner in 0..3 {
            let base = (instance * 10 + corner) as f32;
            bytes.extend_from_slice(&vertex_row(
                [base, base, 0.0, 1.0],
                [0.0, 0.0, 1.0],
                [0.0, 0.0],
            ));
        }
    }
    let first = decode_stream_mesh(&output, &bytes, 6, StreamTopology::TriangleList, 3, 2, 0)
        .expect("first instance");
    assert_eq!(first.position.len(), 3);
    assert_eq!(first.position[0][0], 0.0);
    let second = decode_stream_mesh(&output, &bytes, 6, StreamTopology::TriangleList, 3, 2, 1)
        .expect("second instance");
    assert_eq!(second.position[0][0], 10.0);
}

#[test]
fn line_list_expands_into_segments() {
    let signature = signature();
    let layout = stream_output_layout(&signature).expect("layout");
    let output = stream_vertex_output(&signature, &layout);
    let mut bytes = Vec::new();
    for index in 0..4u32 {
        let x = index as f32;
        bytes.extend_from_slice(&vertex_row([x, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0]));
    }
    let mesh = decode_stream_mesh(&output, &bytes, 4, StreamTopology::LineList, 4, 1, 0)
        .expect("line list decodes");
    assert_eq!(mesh.primitive.len(), 2);
    assert_eq!(mesh.position.len(), 4);
}

#[test]
fn expanded_strip_vertices_decode_in_emission_order() {
    let signature = signature();
    let layout = stream_output_layout(&signature).expect("layout");
    let output = stream_vertex_output(&signature, &layout);
    let mut bytes = Vec::new();
    for index in 0..6u32 {
        let x = index as f32;
        bytes.extend_from_slice(&vertex_row([x, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0]));
    }
    let mesh = decode_stream_mesh(&output, &bytes, 6, StreamTopology::TriangleList, 6, 1, 0)
        .expect("expanded strip decodes");
    assert_eq!(mesh.primitive.len(), 2);
    assert_eq!(mesh.position.len(), 6);
    assert_eq!(mesh.primitive[0].vertex, vec![0, 1, 2]);
    assert_eq!(mesh.primitive[1].vertex, vec![3, 4, 5]);
}

#[test]
fn mismatched_instance_counts_fail_fast() {
    let signature = signature();
    let layout = stream_output_layout(&signature).expect("layout");
    let output = stream_vertex_output(&signature, &layout);
    let bytes = vertex_row([0.0; 4], [0.0; 3], [0.0; 2]);
    assert!(decode_stream_mesh(&output, &bytes, 1, StreamTopology::PointList, 2, 1, 0).is_err());
    assert!(decode_stream_mesh(&output, &bytes, 1, StreamTopology::PointList, 1, 0, 0).is_err());
    assert!(decode_stream_mesh(&output, &bytes, 1, StreamTopology::PointList, 1, 1, 1).is_err());
}
