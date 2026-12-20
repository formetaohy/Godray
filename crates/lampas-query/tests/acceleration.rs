use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_image::PixelFormat;
use lampas_query::acceleration::{
    AabbGeometryInput, AddressRange, BufferSlice, BufferStride, Error, GeometryInput, IndexBuffer,
    IndexFormat, Input, InstanceLayout, InstancesInput, MotionTransformLayout,
    MotionTransformsInput, OmmLinkage, StructureInput, StructureKey, StructureKind,
    TransformLayout, TriangleGeometryInput,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn key(raw: u32, offset: u64) -> StructureKey {
    StructureKey {
        id: id(raw),
        offset,
    }
}

fn floats(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn transform(rows: [[f32; 4]; 3]) -> Vec<u8> {
    rows.into_iter()
        .flatten()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn instance(
    rows: [[f32; 4]; 3],
    custom: u32,
    mask: u8,
    sbt: u32,
    flags: u8,
    reference: u64,
) -> Vec<u8> {
    let mut bytes = transform(rows);
    bytes.extend_from_slice(&(custom | (u32::from(mask) << 24)).to_le_bytes());
    bytes.extend_from_slice(&(sbt | (u32::from(flags) << 24)).to_le_bytes());
    bytes.extend_from_slice(&reference.to_le_bytes());
    bytes
}

#[test]
fn decodes_indexed_triangles_with_range_semantics_and_transform() {
    let vertex_bytes = floats(&[
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 2.0, 0.0, 0.0,
    ]);
    let index_bytes: Vec<u8> = [9u16, 9, 0, 1, 2]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut contents = BTreeMap::new();
    contents.insert(id(1), vertex_bytes);
    contents.insert(id(2), index_bytes);
    contents.insert(
        id(3),
        transform([
            [2.0, 0.0, 0.0, 10.0],
            [0.0, 2.0, 0.0, 20.0],
            [0.0, 0.0, 2.0, 30.0],
        ]),
    );
    let input = Input {
        frame: 1,
        structures: vec![StructureInput {
            event: 7,
            key: key(5, 0),
            kind: StructureKind::BottomLevel,
            flags: 3,
            geometries: vec![GeometryInput::Triangles(TriangleGeometryInput {
                flags: 1,
                vertices: vec![BufferStride {
                    buffer: id(1),
                    offset: 0,
                    stride: 12,
                }],
                vertex_format: PixelFormat::R32G32B32Sfloat,
                index: Some(IndexBuffer {
                    slice: BufferSlice {
                        buffer: id(2),
                        offset: 0,
                    },
                    format: IndexFormat::U16,
                    stride: 0,
                }),
                transform: Some(BufferSlice {
                    buffer: id(3),
                    offset: 0,
                }),
                transform_layout: TransformLayout::RowMajor,
                primitive_count: 1,
                primitive_offset: 4,
                first_vertex: 1,
                transform_offset: 0,
                indirect: false,
            })],
            instances: None,
            source: None,
        }],
        address_space: Vec::new(),
        references: BTreeMap::new(),
    };
    let scene = input.decode(&contents).unwrap();
    assert_eq!(scene.frame, 1);
    let structure = &scene.structures[0];
    assert_eq!(structure.event, 7);
    assert_eq!(structure.key, key(5, 0));
    assert_eq!(structure.flags, 3);
    let lampas_query::acceleration::Geometry::Triangles(triangles) = &structure.geometries[0]
    else {
        panic!("expected triangles");
    };
    assert_eq!(triangles.keyframes.len(), 1);
    let vertices = triangles.keyframes[0][0].vertices;
    assert_eq!(vertices[0], [12.0, 20.0, 30.0]);
    assert_eq!(vertices[1], [10.0, 22.0, 30.0]);
    assert_eq!(vertices[2], [12.0, 22.0, 30.0]);
}

#[test]
fn decodes_two_component_and_normalized_vertex_formats() {
    let mut contents = BTreeMap::new();
    let mut half = Vec::new();
    for value in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
        let bits = half_to_bits(value);
        half.extend_from_slice(&bits.to_le_bytes());
    }
    contents.insert(id(1), half);
    contents.insert(id(2), vec![0, 255, 0, 0, 255, 0, 0, 255, 0]);
    let input = Input {
        structures: vec![StructureInput {
            event: 1,
            key: key(10, 0),
            kind: StructureKind::BottomLevel,
            flags: 0,
            geometries: vec![
                GeometryInput::Triangles(TriangleGeometryInput {
                    flags: 0,
                    vertices: vec![BufferStride {
                        buffer: id(1),
                        offset: 0,
                        stride: 4,
                    }],
                    vertex_format: PixelFormat::R16G16Sfloat,
                    index: None,
                    transform: None,
                    transform_layout: TransformLayout::RowMajor,
                    primitive_count: 1,
                    primitive_offset: 0,
                    first_vertex: 0,
                    transform_offset: 0,
                    indirect: false,
                }),
                GeometryInput::Triangles(TriangleGeometryInput {
                    flags: 0,
                    vertices: vec![BufferStride {
                        buffer: id(2),
                        offset: 0,
                        stride: 3,
                    }],
                    vertex_format: PixelFormat::R8G8B8A8Unorm,
                    index: None,
                    transform: None,
                    transform_layout: TransformLayout::RowMajor,
                    primitive_count: 1,
                    primitive_offset: 0,
                    first_vertex: 0,
                    transform_offset: 0,
                    indirect: false,
                }),
            ],
            instances: None,
            source: None,
        }],
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    let lampas_query::acceleration::Geometry::Triangles(half) = &scene.structures[0].geometries[0]
    else {
        panic!("expected triangles");
    };
    assert_eq!(
        half.keyframes[0][0].vertices,
        [[1.0, 2.0, 0.0], [3.0, 4.0, 0.0], [5.0, 6.0, 0.0]]
    );
    let lampas_query::acceleration::Geometry::Triangles(unorm) = &scene.structures[0].geometries[1]
    else {
        panic!("expected triangles");
    };
    assert_eq!(
        unorm.keyframes[0][0].vertices,
        [[0.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]]
    );
}

fn half_to_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = (bits >> 13) & 0x3ff;
    sign | ((exponent as u16) << 10) | mantissa as u16
}

#[test]
fn decodes_aabbs_with_stride_and_offset() {
    let mut contents = BTreeMap::new();
    let mut bytes = floats(&[-1.0]);
    bytes.extend_from_slice(&floats(&[-2.0, -3.0, 4.0, 5.0, 6.0, 0.0]));
    bytes.extend_from_slice(&[0u8; 8]);
    bytes.extend_from_slice(&floats(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    contents.insert(id(4), bytes);
    let input = Input {
        structures: vec![StructureInput {
            event: 2,
            key: key(11, 0),
            kind: StructureKind::BottomLevel,
            flags: 0,
            geometries: vec![GeometryInput::Aabbs(AabbGeometryInput {
                flags: 2,
                aabbs: vec![BufferStride {
                    buffer: id(4),
                    offset: 0,
                    stride: 32,
                }],
                primitive_count: 2,
                primitive_offset: 4,
                indirect: false,
            })],
            instances: None,
            source: None,
        }],
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    let lampas_query::acceleration::Geometry::Aabbs(aabbs) = &scene.structures[0].geometries[0]
    else {
        panic!("expected aabbs");
    };
    assert_eq!(aabbs.keyframes[0].len(), 2);
    assert_eq!(aabbs.keyframes[0][0].min, [-2.0, -3.0, 4.0]);
    assert_eq!(aabbs.keyframes[0][0].max, [5.0, 6.0, 0.0]);
    assert_eq!(aabbs.keyframes[0][1].min, [1.0, 2.0, 3.0]);
    assert_eq!(aabbs.keyframes[0][1].max, [4.0, 5.0, 6.0]);
}

#[test]
fn decodes_direct_and_reference_resolved_instances() {
    let mut contents = BTreeMap::new();
    let mut instances = instance(
        [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 6.0],
            [0.0, 0.0, 1.0, 7.0],
        ],
        0xabcdef,
        0x7f,
        0x12345,
        4,
        0x1000,
    );
    instances.extend(instance(
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        1,
        255,
        0,
        0,
        0x2010,
    ));
    instances.extend(instance(
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        2,
        255,
        0,
        0,
        0x3000,
    ));
    contents.insert(id(20), instances);
    let input = Input {
        structures: vec![StructureInput {
            event: 9,
            key: key(30, 0),
            kind: StructureKind::TopLevel,
            flags: 0,
            geometries: Vec::new(),
            instances: Some(InstancesInput {
                data: BufferSlice {
                    buffer: id(20),
                    offset: 0,
                },
                count: 3,
                primitive_offset: 0,
                layout: InstanceLayout::Vulkan,
                motion: None,
                indirect: false,
            }),
            source: None,
        }],
        address_space: vec![AddressRange {
            base: 0x2000,
            size: 0x100,
            resource: id(21),
        }],
        references: BTreeMap::from([(0x1000, key(1, 0))]),
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    let structure = &scene.structures[0];
    assert_eq!(structure.kind, StructureKind::TopLevel);
    assert_eq!(structure.instances.len(), 3);
    let first = &structure.instances[0];
    assert_eq!(first.structure, Some(key(1, 0)));
    assert_eq!(first.custom_index, 0xabcdef);
    assert_eq!(first.mask, 0x7f);
    assert_eq!(first.sbt_offset, 0x12345);
    assert_eq!(first.flags, 4);
    assert_eq!(first.transform[0][3], 5.0);
    assert_eq!(first.transform[1][3], 6.0);
    assert_eq!(first.transform[2][3], 7.0);
    assert_eq!(structure.instances[1].structure, Some(key(21, 16)));
    assert_eq!(structure.instances[2].structure, None);
    assert_eq!(structure.instances[2].reference, 0x3000);
}

#[test]
fn decodes_instance_pointer_arrays_and_offset_instances() {
    let mut contents = BTreeMap::new();
    let mut pointers = Vec::new();
    pointers.extend_from_slice(&0x5000u64.to_le_bytes());
    pointers.extend_from_slice(&0x5040u64.to_le_bytes());
    contents.insert(id(22), pointers);
    let mut instances = Vec::new();
    instances.extend(instance(
        [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 3.0],
        ],
        0x11,
        0x40,
        0x22,
        1,
        0x6000,
    ));
    instances.extend(instance(
        [
            [1.0, 0.0, 0.0, 4.0],
            [0.0, 1.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, 6.0],
        ],
        0x33,
        0x80,
        0x44,
        2,
        0x6000,
    ));
    contents.insert(id(23), instances);
    let input = Input {
        structures: vec![StructureInput {
            event: 10,
            key: key(31, 0),
            kind: StructureKind::TopLevel,
            flags: 0,
            geometries: Vec::new(),
            instances: Some(InstancesInput {
                data: BufferSlice {
                    buffer: id(22),
                    offset: 0,
                },
                count: 2,
                primitive_offset: 0,
                layout: InstanceLayout::ArrayOfPointers,
                motion: None,
                indirect: false,
            }),
            source: None,
        }],
        address_space: vec![AddressRange {
            base: 0x5000,
            size: 0x100,
            resource: id(23),
        }],
        references: BTreeMap::from([(0x6000, key(7, 0))]),
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    assert_eq!(scene.structures[0].instances.len(), 2);
    assert_eq!(scene.structures[0].instances[0].custom_index, 0x11);
    assert_eq!(scene.structures[0].instances[0].transform[0][3], 1.0);
    assert_eq!(scene.structures[0].instances[1].custom_index, 0x33);
    assert_eq!(scene.structures[0].instances[1].transform[2][3], 6.0);
    assert_eq!(scene.structures[0].instances[0].structure, Some(key(7, 0)));
    let mut broken = input.clone();
    if let Some(source) = broken.structures[0].instances.as_mut() {
        source.data.buffer = id(22);
    }
    contents.insert(id(22), 0x9999u64.to_le_bytes().to_vec());
    assert_eq!(
        broken.decode(&contents),
        Err(Error::UnresolvedPointer { address: 0x9999 })
    );
}

#[test]
fn decodes_mid_level_instances_and_flattens_transforms_in_obj() {
    let mut contents = BTreeMap::new();
    contents.insert(
        id(10),
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
    );
    contents.insert(
        id(11),
        instance(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 200.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            0,
            0xff,
            0,
            0,
            0x1000,
        ),
    );
    contents.insert(
        id(12),
        instance(
            [
                [1.0, 0.0, 0.0, 100.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            0,
            0xff,
            0,
            0,
            0x2000,
        ),
    );
    let input = Input {
        frame: 1,
        structures: vec![
            StructureInput {
                event: 1,
                key: key(1, 0),
                kind: StructureKind::BottomLevel,
                flags: 0,
                geometries: vec![GeometryInput::Triangles(TriangleGeometryInput {
                    flags: 0,
                    vertices: vec![BufferStride {
                        buffer: id(10),
                        offset: 0,
                        stride: 12,
                    }],
                    vertex_format: PixelFormat::R32G32B32Sfloat,
                    index: None,
                    transform: None,
                    transform_layout: TransformLayout::RowMajor,
                    primitive_count: 1,
                    primitive_offset: 0,
                    first_vertex: 0,
                    transform_offset: 0,
                    indirect: false,
                })],
                instances: None,
                source: None,
            },
            StructureInput {
                event: 2,
                key: key(2, 0),
                kind: StructureKind::MidLevel,
                flags: 0,
                geometries: Vec::new(),
                instances: Some(InstancesInput {
                    data: BufferSlice {
                        buffer: id(11),
                        offset: 0,
                    },
                    count: 1,
                    primitive_offset: 0,
                    layout: InstanceLayout::Vulkan,
                    motion: None,
                    indirect: false,
                }),
                source: None,
            },
            StructureInput {
                event: 3,
                key: key(3, 0),
                kind: StructureKind::TopLevel,
                flags: 0,
                geometries: Vec::new(),
                instances: Some(InstancesInput {
                    data: BufferSlice {
                        buffer: id(12),
                        offset: 0,
                    },
                    count: 1,
                    primitive_offset: 0,
                    layout: InstanceLayout::Vulkan,
                    motion: None,
                    indirect: false,
                }),
                source: None,
            },
        ],
        references: BTreeMap::from([(0x1000, key(1, 0)), (0x2000, key(2, 0))]),
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    assert_eq!(scene.structures[1].kind, StructureKind::MidLevel);
    assert_eq!(scene.structures[1].instances.len(), 1);
    let report = lampas_query::adapter::acceleration::report(
        &scene,
        lampas_query::adapter::acceleration::Selection::default(),
    );
    assert!(report.contains("structure 2 offset 0 kind mid"), "{report}");
    let path = std::env::temp_dir().join(format!(
        "lampas-query-acceleration-mid-{}.obj",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    lampas_query::adapter::acceleration::write_obj(
        &scene,
        lampas_query::adapter::acceleration::Selection::default(),
        &path,
        false,
    )
    .unwrap();
    let obj = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(obj.contains("v 100 200 0"), "{obj}");
    assert!(obj.contains("v 101 200 0"), "{obj}");
    assert!(obj.contains("v 100 201 0"), "{obj}");
}

#[test]
fn decodes_update_builds_and_selects_latest_structure() {
    let mut contents = BTreeMap::new();
    contents.insert(
        id(1),
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
    );
    let geometry = |first_vertex: u32| {
        GeometryInput::Triangles(TriangleGeometryInput {
            flags: 1,
            vertices: vec![BufferStride {
                buffer: id(1),
                offset: 0,
                stride: 12,
            }],
            vertex_format: PixelFormat::R32G32B32Sfloat,
            index: None,
            transform: None,
            transform_layout: TransformLayout::RowMajor,
            primitive_count: 1,
            primitive_offset: 0,
            first_vertex,
            transform_offset: 0,
            indirect: false,
        })
    };
    let input = Input {
        structures: vec![
            StructureInput {
                event: 1,
                key: key(5, 0),
                kind: StructureKind::BottomLevel,
                flags: 1,
                geometries: vec![geometry(0)],
                instances: None,
                source: None,
            },
            StructureInput {
                event: 2,
                key: key(5, 0),
                kind: StructureKind::BottomLevel,
                flags: 33,
                geometries: vec![geometry(0)],
                instances: None,
                source: Some(key(5, 0)),
            },
        ],
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    assert_eq!(scene.structures.len(), 2);
    assert_eq!(scene.structures[0].event, 1);
    assert_eq!(scene.structures[0].source, None);
    assert_eq!(scene.structures[1].event, 2);
    assert_eq!(scene.structures[1].source, Some(key(5, 0)));
    let latest = scene.structure(key(5, 0)).unwrap();
    assert_eq!(latest.event, 2);
    assert_eq!(latest.flags, 33);
}

#[test]
fn reports_missing_content_bounds_stride_and_format_errors() {
    let base = Input {
        structures: vec![StructureInput {
            event: 1,
            key: key(40, 0),
            kind: StructureKind::BottomLevel,
            flags: 0,
            geometries: vec![GeometryInput::Triangles(TriangleGeometryInput {
                flags: 0,
                vertices: vec![BufferStride {
                    buffer: id(1),
                    offset: 0,
                    stride: 12,
                }],
                vertex_format: PixelFormat::R32G32B32Sfloat,
                index: None,
                transform: None,
                transform_layout: TransformLayout::RowMajor,
                primitive_count: 1,
                primitive_offset: 0,
                first_vertex: 0,
                transform_offset: 0,
                indirect: false,
            })],
            instances: None,
            source: None,
        }],
        ..Input::default()
    };
    let empty = BTreeMap::new();
    assert_eq!(
        base.decode(&empty),
        Err(Error::MissingBufferContent { buffer: id(1) })
    );
    let mut short = BTreeMap::new();
    short.insert(id(1), vec![0u8; 12]);
    assert_eq!(
        base.decode(&short),
        Err(Error::BufferOverrun {
            buffer: id(1),
            offset: 12,
            size: 12,
            len: 12,
        })
    );
    let mut contents = BTreeMap::new();
    contents.insert(id(1), vec![0u8; 36]);
    let mut narrow = base.clone();
    if let GeometryInput::Triangles(triangles) = &mut narrow.structures[0].geometries[0] {
        triangles.vertices = vec![BufferStride {
            buffer: id(1),
            offset: 0,
            stride: 8,
        }];
    }
    assert_eq!(
        narrow.decode(&contents),
        Err(Error::ShortStride {
            stride: 8,
            size: 12
        })
    );
    let mut wrong_format = base.clone();
    if let GeometryInput::Triangles(triangles) = &mut wrong_format.structures[0].geometries[0] {
        triangles.vertex_format = PixelFormat::D32Sfloat;
    }
    assert_eq!(
        wrong_format.decode(&contents),
        Err(Error::UnsupportedVertexFormat {
            format: "D32_SFLOAT"
        })
    );
}

#[test]
fn decodes_metal_motion_keyframes_and_component_instance_motion() {
    let mut contents = BTreeMap::new();
    contents.insert(
        id(1),
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
    );
    contents.insert(
        id(2),
        floats(&[5.0, 0.0, 0.0, 6.0, 0.0, 0.0, 5.0, 1.0, 0.0]),
    );
    let mut component = Vec::new();
    for translation in [[0.0f32, 0.0, 0.0], [1.0, 2.0, 3.0]] {
        component.extend(floats(&[1.0, 1.0, 1.0]));
        component.extend(floats(&[0.0, 0.0, 0.0]));
        component.extend(floats(&[0.0, 0.0, 0.0]));
        component.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        component.extend(floats(&translation));
    }
    assert_eq!(component.len(), 128);
    contents.insert(id(3), component);
    let mut descriptor = Vec::new();
    for value in [0u32, 255, 1, 0, 9] {
        descriptor.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0u32, 2, 1, 0] {
        descriptor.extend_from_slice(&value.to_le_bytes());
    }
    descriptor.extend_from_slice(&0.0f32.to_le_bytes());
    descriptor.extend_from_slice(&2.0f32.to_le_bytes());
    assert_eq!(descriptor.len(), 44);
    contents.insert(id(4), descriptor);
    let input = Input {
        frame: 1,
        structures: vec![
            StructureInput {
                event: 1,
                key: key(10, 0),
                kind: StructureKind::BottomLevel,
                flags: 1,
                geometries: vec![GeometryInput::Triangles(TriangleGeometryInput {
                    flags: 0,
                    vertices: vec![
                        BufferStride {
                            buffer: id(1),
                            offset: 0,
                            stride: 12,
                        },
                        BufferStride {
                            buffer: id(2),
                            offset: 0,
                            stride: 12,
                        },
                    ],
                    vertex_format: PixelFormat::R32G32B32Sfloat,
                    index: None,
                    transform: None,
                    transform_layout: TransformLayout::RowMajor,
                    primitive_count: 1,
                    primitive_offset: 0,
                    first_vertex: 0,
                    transform_offset: 0,
                    indirect: false,
                })],
                instances: None,
                source: None,
            },
            StructureInput {
                event: 2,
                key: key(20, 0),
                kind: StructureKind::TopLevel,
                flags: 0,
                geometries: Vec::new(),
                instances: Some(InstancesInput {
                    data: BufferSlice {
                        buffer: id(4),
                        offset: 0,
                    },
                    count: 1,
                    primitive_offset: 0,
                    layout: InstanceLayout::Metal {
                        descriptor_type: 2,
                        stride: 44,
                        transform_layout: TransformLayout::ColumnMajor,
                        structures: vec![id(10)],
                        resource_structures: BTreeMap::new(),
                    },
                    motion: Some(MotionTransformsInput {
                        buffer: Some(BufferSlice {
                            buffer: id(3),
                            offset: 0,
                        }),
                        stride: 64,
                        layout: MotionTransformLayout::Component,
                        count: 2,
                    }),
                    indirect: false,
                }),
                source: None,
            },
        ],
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    let lampas_query::acceleration::Geometry::Triangles(triangles) =
        &scene.structures[0].geometries[0]
    else {
        panic!("expected triangles");
    };
    assert_eq!(triangles.keyframes.len(), 2);
    assert_eq!(triangles.vertices.len(), 2);
    assert_eq!(triangles.keyframes[0][0].vertices[1], [1.0, 0.0, 0.0]);
    assert_eq!(triangles.keyframes[1][0].vertices[0], [5.0, 0.0, 0.0]);
    let instance = &scene.structures[1].instances[0];
    assert_eq!(instance.structure, Some(key(10, 0)));
    assert_eq!(instance.reference, 0);
    assert_eq!(instance.custom_index, 9);
    assert_eq!(instance.mask, 255);
    assert_eq!(instance.sbt_offset, 1);
    let motion = instance.motion.as_ref().unwrap();
    assert_eq!(motion.transforms.len(), 2);
    assert_eq!(motion.start_border_mode, 1);
    assert_eq!(motion.end_border_mode, 0);
    assert_eq!(motion.start_time, 0.0);
    assert_eq!(motion.end_time, 2.0);
    assert_eq!(instance.transform, motion.transforms[0]);
    assert_eq!(motion.transforms[0][0][3], 0.0);
    assert_eq!(motion.transforms[1][0][3], 1.0);
    assert_eq!(motion.transforms[1][1][3], 2.0);
    assert_eq!(motion.transforms[1][2][3], 3.0);
}

#[test]
fn decodes_opacity_micromap_structures_and_omm_triangles() {
    let mut contents = BTreeMap::new();
    contents.insert(
        id(1),
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
    );
    let input = Input {
        frame: 1,
        structures: vec![
            StructureInput {
                event: 1,
                key: key(4, 0),
                kind: StructureKind::OpacityMicromap,
                flags: 4,
                geometries: Vec::new(),
                instances: None,
                source: None,
            },
            StructureInput {
                event: 2,
                key: key(7, 0),
                kind: StructureKind::BottomLevel,
                flags: 0,
                geometries: vec![GeometryInput::OmmTriangles {
                    triangles: TriangleGeometryInput {
                        flags: 1,
                        vertices: vec![BufferStride {
                            buffer: id(1),
                            offset: 0,
                            stride: 12,
                        }],
                        vertex_format: PixelFormat::R32G32B32Sfloat,
                        index: None,
                        transform: None,
                        transform_layout: TransformLayout::RowMajor,
                        primitive_count: 1,
                        primitive_offset: 0,
                        first_vertex: 0,
                        transform_offset: 0,
                        indirect: false,
                    },
                    omm: OmmLinkage {
                        index: Some(IndexBuffer {
                            slice: BufferSlice {
                                buffer: id(5),
                                offset: 0,
                            },
                            format: IndexFormat::U32,
                            stride: 0,
                        }),
                        index_format: 42,
                        base_location: 2,
                        array: Some(BufferSlice {
                            buffer: id(6),
                            offset: 0,
                        }),
                    },
                }],
                instances: None,
                source: None,
            },
        ],
        ..Input::default()
    };
    let scene = input.decode(&contents).unwrap();
    assert_eq!(scene.structures[0].kind, StructureKind::OpacityMicromap);
    assert!(scene.structures[0].geometries.is_empty());
    let lampas_query::acceleration::Geometry::Triangles(triangles) =
        &scene.structures[1].geometries[0]
    else {
        panic!("expected triangles");
    };
    assert_eq!(
        triangles.omm,
        Some(OmmLinkage {
            index: Some(IndexBuffer {
                slice: BufferSlice {
                    buffer: id(5),
                    offset: 0,
                },
                format: IndexFormat::U32,
                stride: 0,
            }),
            index_format: 42,
            base_location: 2,
            array: Some(BufferSlice {
                buffer: id(6),
                offset: 0,
            }),
        })
    );
    let report = lampas_query::adapter::acceleration::report(
        &scene,
        lampas_query::adapter::acceleration::Selection::default(),
    );
    assert!(
        report.contains("kind opacity-micromap flags 4 event 1"),
        "{report}"
    );
    assert!(report.contains("geometry 0 omm-triangles"), "{report}");
    assert!(
        report.contains("geometry 0 omm indices 5@0 index-format U32_UINT base 2 array 6@0"),
        "{report}"
    );
}
