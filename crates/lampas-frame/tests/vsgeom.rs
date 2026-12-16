use lampas_frame::vsgeom::{
    ExportMesh, Primitive, PrimitiveKind, TOPOLOGY_LINE_LIST, TOPOLOGY_LINE_LIST_ADJACENCY,
    TOPOLOGY_LINE_STRIP, TOPOLOGY_LINE_STRIP_ADJACENCY, TOPOLOGY_POINT_LIST, TOPOLOGY_TRIANGLE_FAN,
    TOPOLOGY_TRIANGLE_LIST, TOPOLOGY_TRIANGLE_LIST_ADJACENCY, TOPOLOGY_TRIANGLE_STRIP,
    TOPOLOGY_TRIANGLE_STRIP_ADJACENCY, expand_line_strip, expand_topology,
};

const RESTART: u32 = u32::MAX;

fn flatten(expanded: &[Vec<u32>]) -> Vec<Vec<u32>> {
    expanded.to_vec()
}

#[test]
fn point_list_exports_every_index_as_a_point() {
    let expanded = expand_topology(TOPOLOGY_POINT_LIST, &[0, 1, 2], false).expect("expanded");
    assert_eq!(flatten(&expanded), vec![vec![0], vec![1], vec![2]]);
}

#[test]
fn line_list_pairs_indices_and_drops_incomplete_tail() {
    let expanded = expand_topology(TOPOLOGY_LINE_LIST, &[0, 1, 2, 3, 4], false).expect("expanded");
    assert_eq!(flatten(&expanded), vec![vec![0, 1], vec![2, 3]]);
    let adjacency = expand_topology(TOPOLOGY_LINE_LIST_ADJACENCY, &[9, 0, 1, 8, 7, 2], false)
        .expect("expanded");
    assert_eq!(flatten(&adjacency), vec![vec![0, 1]]);
}

#[test]
fn line_strip_connects_consecutive_vertices_and_breaks_at_restart() {
    let expanded = expand_line_strip(&[0, 1, 2], false);
    assert_eq!(expanded, vec![vec![0, 1], vec![1, 2]]);
    let restarted = expand_line_strip(&[0, 1, RESTART, 2, 3], true);
    assert_eq!(restarted, vec![vec![0, 1], vec![2, 3]]);
    let strip =
        expand_topology(TOPOLOGY_LINE_STRIP, &[0, 1, RESTART, 2, 3], true).expect("expanded");
    assert_eq!(strip, vec![vec![0, 1], vec![2, 3]]);
}

#[test]
fn line_strip_adjacency_uses_interior_vertex_pairs() {
    let expanded = expand_topology(TOPOLOGY_LINE_STRIP_ADJACENCY, &[10, 0, 1, 2, 3, 11], false)
        .expect("expanded");
    assert_eq!(expanded, vec![vec![0, 1], vec![2, 3]]);
}

#[test]
fn triangle_list_groups_triples_and_adjacency_ignores_adjacent_vertices() {
    let expanded =
        expand_topology(TOPOLOGY_TRIANGLE_LIST, &[0, 1, 2, 3, 4, 5], false).expect("expanded");
    assert_eq!(flatten(&expanded), vec![vec![0, 1, 2], vec![3, 4, 5]]);
    let adjacency = expand_topology(
        TOPOLOGY_TRIANGLE_LIST_ADJACENCY,
        &[0, 9, 1, 8, 2, 7, 3, 6, 4, 5, 0, 0],
        false,
    )
    .expect("expanded");
    assert_eq!(flatten(&adjacency), vec![vec![0, 1, 2], vec![3, 4, 0]]);
}

#[test]
fn triangle_strip_alternates_winding_and_restart_reopens() {
    let expanded =
        expand_topology(TOPOLOGY_TRIANGLE_STRIP, &[0, 1, 2, 3, 4], false).expect("expanded");
    assert_eq!(
        flatten(&expanded),
        vec![vec![0, 1, 2], vec![1, 3, 2], vec![2, 3, 4]]
    );
    let restarted = expand_topology(TOPOLOGY_TRIANGLE_STRIP, &[0, 1, 2, RESTART, 3, 4, 5], true)
        .expect("expanded");
    assert_eq!(flatten(&restarted), vec![vec![0, 1, 2], vec![3, 4, 5]]);
}

#[test]
fn triangle_strip_adjacency_uses_even_positions_with_flipped_odd_winding() {
    let stream: Vec<u32> = (0..9).collect();
    let expanded =
        expand_topology(TOPOLOGY_TRIANGLE_STRIP_ADJACENCY, &stream, false).expect("expanded");
    assert_eq!(
        flatten(&expanded),
        vec![vec![0, 2, 4], vec![6, 8, 4]],
        "odd triangles flip winding"
    );
}

#[test]
fn triangle_fan_fans_from_the_first_vertex() {
    let expanded = expand_topology(TOPOLOGY_TRIANGLE_FAN, &[0, 1, 2, 3], false).expect("expanded");
    assert_eq!(flatten(&expanded), vec![vec![0, 1, 2], vec![0, 2, 3]]);
}

#[test]
fn unsupported_topology_fails() {
    let error = expand_topology(10, &[0, 1, 2], false).expect_err("patch list rejected");
    assert!(matches!(
        error,
        lampas_frame::vsgeom::Error::UnsupportedTopology(10)
    ));
}

#[test]
fn obj_writer_emits_positions_uvs_normals_and_faces() {
    let mesh = ExportMesh {
        position: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normal: vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
        uv: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        primitive: vec![
            Primitive {
                kind: PrimitiveKind::Triangle,
                vertex: vec![0, 1, 2],
            },
            Primitive {
                kind: PrimitiveKind::Line,
                vertex: vec![0, 1],
            },
            Primitive {
                kind: PrimitiveKind::Point,
                vertex: vec![2],
            },
        ],
    };
    let obj = mesh.write_obj();
    assert!(obj.contains("v 0 0 0"));
    assert!(obj.contains("v 1 0 0"));
    assert!(obj.contains("vt 0 0"));
    assert!(obj.contains("vn 0 0 1"));
    assert!(obj.contains("f 1/1/1 2/2/2 3/3/3"), "face line: {obj}");
    assert!(obj.contains("l 1/1/1 2/2/2"), "line element: {obj}");
    assert!(obj.contains("p 3/3/3"), "point element: {obj}");
}

#[test]
fn read_vertex_slot_decodes_positions_from_buffer_bytes() {
    use lampas_shader::interface::{MeshBuiltIn, ScalarKind, ScalarType};
    use lampas_shader::meshout::{LeafKind, OutputLeaf};
    use lampas_shader::vsout::{VertexOutput, VertexSlot};
    let scalar = ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    };
    let output = VertexOutput {
        stride: 32,
        slot: vec![
            VertexSlot {
                variable: 30,
                name: "per_vertex".to_owned(),
                location: None,
                component: None,
                built_in: None,
                flat: false,
                offset: 0,
                leaf: vec![OutputLeaf {
                    path: vec![0],
                    offset: 0,
                    kind: LeafKind::Vector { scalar, count: 4 },
                    member_built_in: Some(MeshBuiltIn::Position),
                }],
            },
            VertexSlot {
                variable: 40,
                name: "uv".to_owned(),
                location: Some(0),
                component: None,
                built_in: None,
                flat: false,
                offset: 16,
                leaf: vec![OutputLeaf {
                    path: vec![],
                    offset: 0,
                    kind: LeafKind::Vector { scalar, count: 2 },
                    member_built_in: None,
                }],
            },
        ],
        spec_id: 63,
    };
    let mut bytes = vec![0u8; 64];
    for slot in 0..2u32 {
        let base = (slot * 32) as usize;
        for (component, value) in [1.0f32 + slot as f32, 2.0, 3.0, 1.0].iter().enumerate() {
            bytes[base + component * 4..base + component * 4 + 4]
                .copy_from_slice(&value.to_le_bytes());
        }
        bytes[base + 16..base + 20].copy_from_slice(&(0.5f32).to_le_bytes());
        bytes[base + 20..base + 24].copy_from_slice(&(0.25f32).to_le_bytes());
    }
    let first = lampas_frame::vsgeom::read_vertex_slot(&output, &bytes, 0).expect("slot zero");
    assert_eq!(first[0], vec![1.0, 2.0, 3.0, 1.0]);
    assert_eq!(first[1], vec![0.5, 0.25]);
    let second = lampas_frame::vsgeom::read_vertex_slot(&output, &bytes, 1).expect("slot one");
    assert_eq!(second[0], vec![2.0, 2.0, 3.0, 1.0]);
    let truncated = lampas_frame::vsgeom::read_vertex_slot(&output, &bytes, 2);
    assert!(matches!(
        truncated,
        Err(lampas_frame::vsgeom::Error::Truncated { slot: 2 })
    ));
}

#[test]
fn decode_export_mesh_assembles_positions_and_primitives() {
    use lampas_frame::vsgeom::{VsDraw, decode_export_mesh, slot_of};
    use lampas_shader::interface::{MeshBuiltIn, ScalarKind, ScalarType};
    use lampas_shader::meshout::{LeafKind, OutputLeaf};
    use lampas_shader::vsout::{VertexMapping, VertexOutput, VertexSlot};
    let scalar = ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    };
    let output = VertexOutput {
        stride: 16,
        slot: vec![VertexSlot {
            variable: 30,
            name: "per_vertex".to_owned(),
            location: None,
            component: None,
            built_in: None,
            flat: false,
            offset: 0,
            leaf: vec![OutputLeaf {
                path: vec![0],
                offset: 0,
                kind: LeafKind::Vector { scalar, count: 4 },
                member_built_in: Some(MeshBuiltIn::Position),
            }],
        }],
        spec_id: 63,
    };
    let mapping = VertexMapping {
        span: 3,
        vertex_base: 0,
        instance_base: 0,
    };
    let mut bytes = vec![0u8; 16 * 3];
    let positions = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    for vertex in 0..3u32 {
        let base = vertex as usize * 16;
        for component in 0..3 {
            bytes[base + component * 4..base + component * 4 + 4]
                .copy_from_slice(&positions[vertex as usize][component].to_le_bytes());
        }
    }
    let draws = vec![VsDraw {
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
    }];
    assert_eq!(slot_of(&mapping, 0, 0), 0);
    assert_eq!(slot_of(&mapping, 0, 2), 2);
    let mesh = decode_export_mesh(
        &output,
        &bytes,
        &mapping,
        TOPOLOGY_TRIANGLE_LIST,
        false,
        &draws,
        0,
        0,
    )
    .expect("decoded mesh");
    assert_eq!(mesh.position.len(), 3);
    assert_eq!(mesh.position[1], [1.0, 0.0, 0.0]);
    assert_eq!(mesh.primitive.len(), 1);
    assert_eq!(mesh.primitive[0].vertex, vec![0, 1, 2]);
    let obj = mesh.write_obj();
    assert!(obj.contains("f 1 2 3"));
}

#[test]
fn patch_list_exports_control_cage_edges_per_patch() {
    use lampas_frame::vsgeom::{TOPOLOGY_PATCH_LIST, expand_topology_with_patches};
    let quad =
        expand_topology_with_patches(TOPOLOGY_PATCH_LIST, &[0, 1, 2, 3, 4, 5, 6, 7], false, 4)
            .expect("expanded");
    assert_eq!(
        quad,
        vec![
            vec![0, 1],
            vec![1, 2],
            vec![2, 3],
            vec![4, 5],
            vec![5, 6],
            vec![6, 7]
        ]
    );
    let trailing = expand_topology_with_patches(TOPOLOGY_PATCH_LIST, &[0, 1, 2, 3, 4], false, 3)
        .expect("expanded");
    assert_eq!(
        trailing,
        vec![vec![0, 1], vec![1, 2], vec![3, 4], vec![4, 4]]
    );
    let restarted =
        expand_topology_with_patches(TOPOLOGY_PATCH_LIST, &[0, 1, 2, RESTART, 3, 4, 5], true, 3)
            .expect("expanded");
    assert_eq!(
        restarted,
        vec![vec![0, 1], vec![1, 2], vec![3, 4], vec![4, 5]]
    );
    let zero_points = expand_topology_with_patches(TOPOLOGY_PATCH_LIST, &[0, 1, 2], false, 0);
    assert!(zero_points.is_err());
}

#[test]
fn obj_writer_falls_back_to_plain_indices_without_attributes() {
    let mesh = ExportMesh {
        position: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normal: Vec::new(),
        uv: Vec::new(),
        primitive: vec![Primitive {
            kind: PrimitiveKind::Triangle,
            vertex: vec![0, 1, 2],
        }],
    };
    let obj = mesh.write_obj();
    assert!(obj.contains("f 1 2 3"), "plain face: {obj}");
}

#[test]
fn decode_export_cage_assembles_control_point_positions_and_loop_edges() {
    use lampas_frame::vsgeom::decode_export_cage;
    use lampas_shader::interface::{MeshBuiltIn, ScalarKind, ScalarType};
    use lampas_shader::meshout::{LeafKind, OutputLeaf};
    use lampas_shader::vsout::VertexSlot;
    let scalar = ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    };
    let slots = vec![VertexSlot {
        variable: 30,
        name: "per_vertex".to_owned(),
        location: None,
        component: None,
        built_in: None,
        flat: false,
        offset: 0,
        leaf: vec![OutputLeaf {
            path: vec![0],
            offset: 0,
            kind: LeafKind::Vector { scalar, count: 4 },
            member_built_in: Some(MeshBuiltIn::Position),
        }],
    }];
    let stride = 16u32;
    let patches = 2u32;
    let output_vertices = 3u32;
    let total = patches * output_vertices;
    let mut bytes = vec![0u8; (total * stride) as usize];
    for index in 0..total {
        let base = (index * stride) as usize;
        for (component, value) in [index as f32, 0.0, 0.0, 1.0].iter().enumerate() {
            bytes[base + component * 4..base + component * 4 + 4]
                .copy_from_slice(&value.to_le_bytes());
        }
    }
    let mesh =
        decode_export_cage(stride, &slots, &bytes, patches, output_vertices).expect("cage decoded");
    assert_eq!(mesh.position.len(), total as usize);
    assert_eq!(mesh.position[2], [2.0, 0.0, 0.0]);
    let edges: Vec<Vec<u32>> = mesh
        .primitive
        .iter()
        .map(|primitive| primitive.vertex.clone())
        .collect();
    assert_eq!(
        edges,
        vec![
            vec![0, 1],
            vec![1, 2],
            vec![2, 0],
            vec![3, 4],
            vec![4, 5],
            vec![5, 3]
        ]
    );
    let obj = mesh.write_obj();
    assert!(obj.contains("l 1 2"), "cage loop edge: {obj}");
    assert!(obj.contains("l 3 1"), "cage closing edge: {obj}");
}
