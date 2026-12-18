use lampas_shader::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use lampas_shader::meshout::{LeafKind, OutputLeaf};
use lampas_shader::msltess::{TessCageOutput, TessCageRecord, TessOutput, TessRecord};
use lampas_shader::vsout::VertexSlot;

fn position_slot() -> VertexSlot {
    VertexSlot {
        variable: 0,
        name: "position".to_owned(),
        location: None,
        component: None,
        built_in: Some(MeshBuiltIn::Position),
        flat: false,
        offset: 0,
        leaf: vec![OutputLeaf {
            path: Vec::new(),
            offset: 0,
            kind: LeafKind::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::Float,
                    width: 32,
                },
                count: 4,
            },
            member_built_in: None,
        }],
    }
}

fn output() -> TessOutput {
    TessOutput {
        stride: 16,
        patch_id_offset: 0,
        tesscoord_offset: 8,
        tesscoord_components: 2,
        instance_offset: 16,
        record_capacity: 8,
        slot: vec![position_slot()],
        cage: Some(TessCageOutput {
            patch_stride: 80,
            control_point_stride: 16,
            control_points: 4,
            base_offset: 8 + 8 * 16,
            capacity: 4,
            slot: vec![position_slot()],
        }),
    }
}

#[test]
fn exports_metal_tessellation_vertices_and_control_cage() {
    let output = output();
    let record = TessRecord {
        ordinal: 0,
        patch: 0,
        instance: 0,
        tesscoord: [0.5, 0.5, 0.0],
        values: vec![[1.0, 2.0, 3.0, 1.0]],
    };
    let mesh = lampas_frame::tessgeom::metal_post_tess_mesh(&output, &[record])
        .expect("post-tessellation mesh exports");
    assert_eq!(mesh.position, vec![[1.0, 2.0, 3.0]]);
    assert_eq!(mesh.primitive.len(), 1);
    let obj = mesh.write_obj();
    assert!(obj.contains("p 1"), "{obj}");

    let points = (0..4)
        .map(|corner| vec![[corner as f64, 4.0, 5.0, 1.0]])
        .collect();
    let cage = TessCageRecord {
        patch: 0,
        instance: 0,
        points,
    };
    let mesh = lampas_frame::tessgeom::metal_cage_mesh(
        &output,
        output.cage.as_ref().expect("cage output"),
        &[cage],
    )
    .expect("control cage exports");
    assert_eq!(mesh.position.len(), 4);
    assert_eq!(mesh.primitive.len(), 4);
    let obj = mesh.write_obj();
    assert!(obj.contains("l 1 2"), "{obj}");
    assert!(obj.contains("l 2 4"), "{obj}");
    assert!(obj.contains("l 4 3"), "{obj}");
    assert!(obj.contains("l 3 1"), "{obj}");
}

#[test]
fn reconstructs_metal_post_tessellation_triangles() {
    let base_output = output();
    let corners = [
        [0.0f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let mut records: Vec<TessRecord> = corners
        .iter()
        .enumerate()
        .map(|(index, coord)| TessRecord {
            ordinal: index as u32,
            patch: 0,
            instance: 0,
            tesscoord: *coord,
            values: vec![[f64::from(coord[0]), f64::from(coord[1]), 0.0, 1.0]],
        })
        .collect();
    records.push(TessRecord {
        ordinal: 4,
        patch: 0,
        instance: 0,
        tesscoord: [0.5, 0.5, 0.0],
        values: vec![[0.5, 0.5, 0.0, 1.0]],
    });
    let mesh = lampas_frame::tessgeom::metal_post_tess_mesh(&base_output, &records)
        .expect("post-tessellation mesh exports");
    assert_eq!(mesh.position.len(), 5);
    assert_eq!(mesh.primitive.len(), 4);
    assert!(
        mesh.primitive
            .iter()
            .all(|primitive| primitive.kind == lampas_frame::vsgeom::PrimitiveKind::Triangle)
    );
    let obj = mesh.write_obj();
    assert!(obj.contains("f "), "{obj}");
    assert!(!obj.contains("p "), "{obj}");

    let mut triangle_output = base_output;
    triangle_output.tesscoord_components = 3;
    let triangle_records: Vec<TessRecord> = [
        [1.0f32, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.5, 0.5, 0.0],
        [0.5, 0.0, 0.5],
        [0.0, 0.5, 0.5],
    ]
    .iter()
    .enumerate()
    .map(|(index, coord)| TessRecord {
        ordinal: index as u32,
        patch: 0,
        instance: 0,
        tesscoord: *coord,
        values: vec![[
            f64::from(coord[0]),
            f64::from(coord[1]),
            f64::from(coord[2]),
            1.0,
        ]],
    })
    .collect();
    let mesh = lampas_frame::tessgeom::metal_post_tess_mesh(&triangle_output, &triangle_records)
        .expect("triangle patch exports");
    assert_eq!(mesh.position.len(), 6);
    assert_eq!(mesh.primitive.len(), 4);
    assert!(
        mesh.primitive
            .iter()
            .all(|primitive| primitive.kind == lampas_frame::vsgeom::PrimitiveKind::Triangle)
    );
}
