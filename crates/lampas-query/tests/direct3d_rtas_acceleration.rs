use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_direct3d::file::{Capture, write};
use lampas_format::reader::Verification;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lampas-query-rtas-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn buffer(id_value: u32, name: &str, size: u64, address: u64) -> Vec<md::Record> {
    vec![
        md::Record::Resource {
            id: id(id_value),
            created: 1,
            resource: md::ResourceDesc {
                name: name.to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::BufferAddress {
            resource: id(id_value),
            address,
        },
    ]
}

fn content(resource: u32, data: Vec<u8>) -> md::Record {
    md::Record::Content {
        frame: 1,
        stage: ContentStage::End,
        resource: id(resource),
        data,
    }
}

fn header() -> Vec<md::Record> {
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Queue {
            id: id(30),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
    ]
}

fn frame(commands: Vec<md::Command>) -> Vec<md::Record> {
    vec![
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(30),
                commands,
            },
        },
        md::Record::FrameEnd(1),
    ]
}

fn load(scratch: &Scratch, name: &str, records: &[md::Record]) -> Capture {
    let path = scratch.dir.join(format!("{name}.lcap"));
    write(&path, records).unwrap();
    Capture::load(&path, Verification::Complete).unwrap()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn cluster_limits(max_arg_count: u32, triangles: u32, vertices: u32) -> md::RtAsClusterLimits {
    md::RtAsClusterLimits {
        max_arg_count,
        max_geometry_index_value: 1,
        max_unique_geometry_index_and_flags_count_per_cluster: 1,
        max_triangle_count_per_cluster: triangles,
        max_unique_vertex_index_count_per_cluster: vertices,
        max_total_triangle_count: triangles,
        max_sum_of_unique_vertex_index_counts: vertices,
        max_opacity_micromap_indices_per_cluster: 0,
    }
}

fn cluster_args(triangle_count: u16, vertex_address: u64, index_address: u64) -> Vec<u8> {
    let mut entry = vec![0u8; 80];
    entry[8..10].copy_from_slice(&triangle_count.to_le_bytes());
    entry[10..12].copy_from_slice(&triangle_count.saturating_mul(3).to_le_bytes());
    entry[32..40].copy_from_slice(&vertex_address.to_le_bytes());
    entry[40..48].copy_from_slice(&index_address.to_le_bytes());
    entry
}

#[test]
fn direct3d_cluster_triangle_operations_decode_and_export_obj() {
    let scratch = Scratch::new("cluster");
    let mut records = header();
    records.extend(buffer(1, "vertices", 36, 0x1000));
    records.extend(buffer(2, "indices", 6, 0x2000));
    records.extend(buffer(3, "cluster-args", 80, 0x3000));
    records.extend(buffer(4, "result-addresses", 8, 0x5000));
    records.extend(buffer(5, "cluster-destination", 256, 0x4000));
    records.extend(buffer(6, "arg-count", 4, 0x6000));
    records.extend(buffer(7, "scratch", 256, 0x7000));
    records.push(content(
        1,
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
    ));
    records.push(content(
        2,
        [0u16, 1, 2]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
    ));
    records.push(content(3, cluster_args(1, 0x1000, 0x2000)));
    records.push(content(4, 0x4000u64.to_le_bytes().to_vec()));
    records.push(content(6, 1u32.to_le_bytes().to_vec()));
    records.extend(frame(vec![md::Command::ExecuteIndirectRtasOperations {
        flags: 0,
        operations: vec![md::RtAsOperationDesc {
            inputs: md::RtAsOperationInputs::BuildClasFromTriangles {
                cluster_limits: cluster_limits(1, 1, 3),
                flags: 0,
                mode: 1,
                vertex_format: 2,
                index_format: 2,
                geometry_index_and_flags_index_format: 0,
                opacity_micromap_index_format: 0,
                position_parameter: 0,
            },
            data: md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                address_resolution_flags: 0,
                batch_result_data: Some(md::BufferAddress {
                    resource: id(5),
                    offset: 0,
                }),
                batch_scratch_data: Some(md::BufferAddress {
                    resource: id(7),
                    offset: 0,
                }),
                result_address_array: Some(md::BufferStride {
                    address: md::BufferAddress {
                        resource: id(4),
                        offset: 0,
                    },
                    stride: 8,
                }),
                result_size_array: None,
                indirect_argument_array: Some(md::BufferStride {
                    address: md::BufferAddress {
                        resource: id(3),
                        offset: 0,
                    },
                    stride: 80,
                }),
                indirect_argument_array_size: Some(md::BufferAddress {
                    resource: id(6),
                    offset: 0,
                }),
                tools_info: None,
            }),
        }],
    }]));
    let capture = load(&scratch, "cluster", &records);
    let scene = lampas_query::adapter::direct3d::acceleration::scene(&capture, 1).unwrap();
    assert_eq!(scene.structures.len(), 1);
    let structure = &scene.structures[0];
    assert_eq!(
        structure.kind,
        lampas_query::acceleration::StructureKind::Cluster
    );
    assert_eq!(structure.key.id, id(5));
    assert_eq!(structure.key.offset, 0);
    assert_eq!(structure.geometries[0].triangles().len(), 1);
    assert_eq!(
        structure.geometries[0].triangles()[0].vertices,
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    );
    let report = lampas_query::adapter::acceleration::report(
        &scene,
        lampas_query::adapter::acceleration::Selection::default(),
    );
    assert!(
        report.contains("structure 5 offset 0 kind cluster"),
        "{report}"
    );
    let path = scratch.dir.join("cluster.obj");
    lampas_query::adapter::acceleration::write_obj(
        &scene,
        lampas_query::adapter::acceleration::Selection::default(),
        &path,
        true,
    )
    .unwrap();
    let obj = std::fs::read_to_string(path).unwrap();
    assert!(obj.contains("f 1 2 3"), "{obj}");
}

#[test]
fn direct3d_partitioned_tlas_operations_decode_instances_translation_and_export() {
    let scratch = Scratch::new("partition");
    let mut records = header();
    records.extend(buffer(1, "vertices", 36, 0x1000));
    records.extend(buffer(2, "indices", 6, 0x2000));
    records.extend(buffer(20, "blas-destination", 512, 0x8000));
    records.extend(buffer(10, "ptlas", 512, 0x9000));
    records.extend(buffer(11, "ptlas-scratch", 256, 0x9100));
    records.extend(buffer(12, "op-count", 4, 0x9200));
    records.extend(buffer(13, "operations", 48, 0x9300));
    records.extend(buffer(14, "write-instances", 208, 0x9400));
    records.extend(buffer(15, "translations", 16, 0x9500));
    records.push(content(
        1,
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
    ));
    records.push(content(
        2,
        [0u16, 1, 2]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
    ));
    records.push(content(12, 2u32.to_le_bytes().to_vec()));
    let mut operations = vec![0u8; 48];
    operations[0..4].copy_from_slice(&0u32.to_le_bytes());
    operations[4..8].copy_from_slice(&2u32.to_le_bytes());
    operations[8..16].copy_from_slice(&0x9400u64.to_le_bytes());
    operations[16..24].copy_from_slice(&104u64.to_le_bytes());
    operations[24..28].copy_from_slice(&2u32.to_le_bytes());
    operations[28..32].copy_from_slice(&1u32.to_le_bytes());
    operations[32..40].copy_from_slice(&0x9500u64.to_le_bytes());
    operations[40..48].copy_from_slice(&0u64.to_le_bytes());
    records.push(content(13, operations));
    let mut args = vec![0u8; 208];
    for (slot, (translation, instance_id, partition)) in
        [((10.0f32, 20.0, 30.0), 5u32, 0u32), ((5.0, 6.0, 7.0), 6, 1)]
            .into_iter()
            .enumerate()
    {
        let base = slot * 104;
        let transform = [
            1.0f32,
            0.0,
            0.0,
            translation.0,
            0.0,
            1.0,
            0.0,
            translation.1,
            0.0,
            0.0,
            1.0,
            translation.2,
        ];
        for (index, value) in transform.iter().enumerate() {
            args[base + index * 4..base + index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        args[base + 48..base + 52].copy_from_slice(&instance_id.to_le_bytes());
        args[base + 52..base + 56].copy_from_slice(&0xffu32.to_le_bytes());
        args[base + 56..base + 60].copy_from_slice(&7u32.to_le_bytes());
        args[base + 64..base + 72].copy_from_slice(&0x8000u64.to_le_bytes());
        args[base + 72..base + 76].copy_from_slice(&(slot as u32).to_le_bytes());
        args[base + 76..base + 80].copy_from_slice(&partition.to_le_bytes());
    }
    records.push(content(14, args));
    let mut translation = Vec::new();
    translation.extend_from_slice(&0u32.to_le_bytes());
    for value in [1.0f32, 2.0, 3.0] {
        translation.extend_from_slice(&value.to_le_bytes());
    }
    records.push(content(15, translation));
    records.extend(frame(vec![
        md::Command::BuildRaytracingAccelerationStructure {
            build: md::AccelerationStructureBuild {
                destination: md::BufferAddress {
                    resource: id(20),
                    offset: 0,
                },
                inputs: md::AccelerationStructureInputs::BottomLevel {
                    flags: 0,
                    descs_layout: 0,
                    geometries: vec![md::AccelerationStructureGeometry::Triangles {
                        flags: 1,
                        triangles: md::TrianglesGeometry {
                            transform: None,
                            index_format: 57,
                            vertex_format: 6,
                            index_count: 3,
                            vertex_count: 3,
                            index_buffer: Some(md::BufferAddress {
                                resource: id(2),
                                offset: 0,
                            }),
                            vertex_buffer: Some(md::BufferStride {
                                address: md::BufferAddress {
                                    resource: id(1),
                                    offset: 0,
                                },
                                stride: 12,
                            }),
                        },
                    }],
                },
                source: None,
                scratch: None,
                postbuild: Vec::new(),
            },
        },
        md::Command::ExecuteIndirectRtasOperations {
            flags: 0,
            operations: vec![md::RtAsOperationDesc {
                inputs: md::RtAsOperationInputs::PartitionedTlas {
                    flags: 4,
                    instance_count: 2,
                    max_instance_per_partition_count: 1,
                    partition_count: 2,
                    max_instance_in_global_partition_count: 1,
                },
                data: md::RtAsOperationData::PartitionedTlas(
                    md::RtAsPartitionedTlasOperationData {
                        source: None,
                        destination: Some(md::BufferAddress {
                            resource: id(10),
                            offset: 0,
                        }),
                        scratch: Some(md::BufferAddress {
                            resource: id(11),
                            offset: 0,
                        }),
                        indirect_operation_count: Some(md::BufferAddress {
                            resource: id(12),
                            offset: 0,
                        }),
                        indirect_operations: Some(md::BufferAddress {
                            resource: id(13),
                            offset: 0,
                        }),
                    },
                ),
            }],
        },
    ]));
    let capture = load(&scratch, "partition", &records);
    let scene = lampas_query::adapter::direct3d::acceleration::scene(&capture, 1).unwrap();
    assert_eq!(scene.structures.len(), 2);
    let top = scene
        .structures
        .iter()
        .find(|structure| structure.key.id == id(10))
        .expect("partitioned top-level");
    assert_eq!(
        top.kind,
        lampas_query::acceleration::StructureKind::TopLevel
    );
    assert_eq!(top.event, 2);
    assert_eq!(top.instances.len(), 2);
    assert_eq!(top.instances[0].reference, 0x8000);
    assert_eq!(
        top.instances[0].structure,
        Some(lampas_query::acceleration::StructureKey {
            id: id(20),
            offset: 0
        })
    );
    assert_eq!(top.instances[0].transform[0][3], 11.0);
    assert_eq!(top.instances[0].transform[1][3], 22.0);
    assert_eq!(top.instances[0].transform[2][3], 33.0);
    assert_eq!(top.instances[1].transform[0][3], 5.0);
    assert_eq!(top.instances[1].transform[1][3], 6.0);
    assert_eq!(top.instances[1].transform[2][3], 7.0);
    let report = lampas_query::adapter::acceleration::report(
        &scene,
        lampas_query::adapter::acceleration::Selection::default(),
    );
    assert!(
        report.contains("structure 10 offset 0 kind top flags 4 event 2"),
        "{report}"
    );
    assert!(report.contains("instance 0 blas 20@0"), "{report}");
    let path = scratch.dir.join("partition.obj");
    lampas_query::adapter::acceleration::write_obj(
        &scene,
        lampas_query::adapter::acceleration::Selection::default(),
        &path,
        true,
    )
    .unwrap();
    let obj = std::fs::read_to_string(path).unwrap();
    assert!(obj.contains("f 1 2 3"), "{obj}");
    assert!(obj.contains("v 11 22 33"), "{obj}");
}
