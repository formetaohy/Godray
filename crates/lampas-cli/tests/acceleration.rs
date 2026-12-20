use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_direct3d::file as direct3d_file;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-acceleration-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

struct Reply {
    text: String,
    code: i32,
}

fn run_command(line: String) -> Reply {
    let mut input = line;
    input.push('\n');
    let mut output = Vec::new();
    run_session(Cursor::new(input.into_bytes()), &mut output, false).unwrap();
    let text = String::from_utf8(output).unwrap();
    let prefix = format!("{END_SENTINEL} ");
    let start = text.find(&prefix).expect("missing sentinel");
    let end = text[start + prefix.len()..]
        .find('\n')
        .map(|offset| start + prefix.len() + offset)
        .unwrap_or(text.len());
    let code = text[start + prefix.len()..end].trim().parse().unwrap();
    Reply {
        text: text[..start].to_owned(),
        code,
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn buffer(size: u64, flags: u32) -> md::ResourceDesc {
    md::ResourceDesc {
        name: String::new(),
        heap: md::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Buffer { size },
        placement: md::ResourcePlacement::Committed,
    }
}

fn floats(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn instance(reference: u64) -> Vec<u8> {
    let mut bytes = floats(&[
        1.0, 0.0, 0.0, 10.0, 0.0, 1.0, 0.0, 20.0, 0.0, 0.0, 1.0, 30.0,
    ]);
    bytes.extend_from_slice(&(5u32 | (0x7fu32 << 24)).to_le_bytes());
    bytes.extend_from_slice(&(7u32 | (4u32 << 24)).to_le_bytes());
    bytes.extend_from_slice(&reference.to_le_bytes());
    bytes
}

fn write_direct3d_capture(path: &Path) {
    let vertex = id(1);
    let index = id(2);
    let instances = id(3);
    let blas = id(4);
    let tlas = id(5);
    let queue = id(10);
    let index_data: Vec<u8> = [0u16, 1, 2]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: vertex,
            created: 1,
            resource: buffer(36, 0),
        },
        md::Record::Resource {
            id: index,
            created: 1,
            resource: buffer(6, 0),
        },
        md::Record::Resource {
            id: instances,
            created: 1,
            resource: buffer(64, 0),
        },
        md::Record::Resource {
            id: blas,
            created: 1,
            resource: buffer(1024, md::RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE),
        },
        md::Record::Resource {
            id: tlas,
            created: 1,
            resource: buffer(1024, md::RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE),
        },
        md::Record::BufferAddress {
            resource: blas,
            address: 0x5000,
        },
        md::Record::BufferAddress {
            resource: tlas,
            address: 0x6000,
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: md::BufferAddress {
                                resource: blas,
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
                                            resource: index,
                                            offset: 0,
                                        }),
                                        vertex_buffer: Some(md::BufferStride {
                                            address: md::BufferAddress {
                                                resource: vertex,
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
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: md::BufferAddress {
                                resource: tlas,
                                offset: 0,
                            },
                            inputs: md::AccelerationStructureInputs::TopLevel {
                                flags: 0,
                                descs_layout: 0,
                                num_descs: 1,
                                instance_descs: Some(md::BufferAddress {
                                    resource: instances,
                                    offset: 0,
                                }),
                            },
                            source: None,
                            scratch: None,
                            postbuild: Vec::new(),
                        },
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: vertex,
            data: floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: index,
            data: index_data,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: instances,
            data: instance(0x5000),
        },
    ];
    direct3d_file::write(path, &records).unwrap();
}

#[test]
fn direct3d_acceleration_tracks_update_builds_and_source() {
    let dir = TempDir::new("d3d12-update");
    let capture = dir.path().join("capture.lcap");
    let vertex = id(1);
    let blas = id(4);
    let queue = id(10);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: vertex,
            created: 1,
            resource: buffer(36, 0),
        },
        md::Record::Resource {
            id: blas,
            created: 1,
            resource: buffer(1024, md::RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE),
        },
        md::Record::BufferAddress {
            resource: blas,
            address: 0x5000,
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: md::BufferAddress {
                                resource: blas,
                                offset: 0,
                            },
                            inputs: md::AccelerationStructureInputs::BottomLevel {
                                flags: 1,
                                descs_layout: 0,
                                geometries: vec![md::AccelerationStructureGeometry::Triangles {
                                    flags: 1,
                                    triangles: md::TrianglesGeometry {
                                        transform: None,
                                        index_format: 0,
                                        vertex_format: 6,
                                        index_count: 0,
                                        vertex_count: 3,
                                        index_buffer: None,
                                        vertex_buffer: Some(md::BufferStride {
                                            address: md::BufferAddress {
                                                resource: vertex,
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
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: md::BufferAddress {
                                resource: blas,
                                offset: 0,
                            },
                            inputs: md::AccelerationStructureInputs::BottomLevel {
                                flags: 33,
                                descs_layout: 0,
                                geometries: vec![md::AccelerationStructureGeometry::Triangles {
                                    flags: 1,
                                    triangles: md::TrianglesGeometry {
                                        transform: None,
                                        index_format: 0,
                                        vertex_format: 6,
                                        index_count: 0,
                                        vertex_count: 3,
                                        index_buffer: None,
                                        vertex_buffer: Some(md::BufferStride {
                                            address: md::BufferAddress {
                                                resource: vertex,
                                                offset: 0,
                                            },
                                            stride: 12,
                                        }),
                                    },
                                }],
                            },
                            source: Some(md::BufferAddress {
                                resource: blas,
                                offset: 0,
                            }),
                            scratch: None,
                            postbuild: Vec::new(),
                        },
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: vertex,
            data: floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("acceleration {quoted_capture} --frame 1"));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        reply.text.starts_with("frame 1 structures 2\n"),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("structure 4 offset 0 kind bottom flags 1 event 1"),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("structure 4 offset 0 kind bottom flags 33 event 2"),
        "{}",
        reply.text
    );
    assert!(reply.text.contains("source 4@0\n"), "{}", reply.text);
    let first = run_command(format!("acceleration {quoted_capture} --frame 1 --event 1"));
    assert_eq!(first.code, 0, "{}", first.text);
    assert!(
        first.text.starts_with("frame 1 structures 1\n"),
        "{}",
        first.text
    );
    assert!(!first.text.contains("source 4@0"), "{}", first.text);
    let second = run_command(format!("acceleration {quoted_capture} --frame 1 --event 2"));
    assert_eq!(second.code, 0, "{}", second.text);
    assert!(second.text.contains("event 2"), "{}", second.text);
    assert!(second.text.contains("source 4@0"), "{}", second.text);
}

#[test]
fn direct3d_acceleration_reports_structures_instances_and_exports_obj() {
    let dir = TempDir::new("d3d12");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture);
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("acceleration {quoted_capture} --frame 1"));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        reply.text.starts_with("frame 1 structures 2\n"),
        "{}",
        reply.text
    );
    assert!(
        reply.text.contains(
            "structure 4 offset 0 kind bottom flags 0 event 1 geometries 1 instances 0 primitives 1"
        ),
        "{}",
        reply.text
    );
    assert!(
        reply.text.contains(
            "geometry 0 triangles flags 1 primitives 1 vertices 1@0 format R32G32B32_SFLOAT stride 12 indices 2@0 index-format U16_UINT primitive-offset 0 first-vertex 0 transform - indirect 0"
        ),
        "{}",
        reply.text
    );
    assert!(
        reply.text.contains(
            "structure 5 offset 0 kind top flags 0 event 2 geometries 0 instances 1 primitives 0"
        ),
        "{}",
        reply.text
    );
    assert!(
        reply.text.contains(
            "instance 0 blas 4@0 transform 1,0,0,10,0,1,0,20,0,0,1,30 mask 127 custom 5 sbt 7 flags 4"
        ),
        "{}",
        reply.text
    );
    let json = run_command(format!("acceleration {quoted_capture} --frame 1 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    let structures = parsed["structures"].as_array().unwrap();
    assert_eq!(structures.len(), 2);
    let blas = structures
        .iter()
        .find(|structure| structure["id"] == 4)
        .unwrap();
    assert_eq!(blas["kind"], "bottom");
    assert_eq!(blas["event"], 1);
    assert_eq!(blas["primitives"], 1);
    assert_eq!(blas["geometry"][0]["kind"], "triangles");
    assert_eq!(blas["geometry"][0]["flags"], 1);
    assert_eq!(blas["geometry"][0]["vertices"][0]["buffer"], 1);
    assert_eq!(blas["geometry"][0]["vertices"][0]["stride"], 12);
    assert_eq!(blas["geometry"][0]["indices"]["buffer"], 2);
    assert_eq!(blas["geometry"][0]["indices"]["format"], "U16_UINT");
    assert_eq!(blas["geometry"][0]["indirect"], false);
    let tlas = structures
        .iter()
        .find(|structure| structure["id"] == 5)
        .unwrap();
    assert_eq!(tlas["kind"], "top");
    assert_eq!(tlas["instances"], 1);
    assert_eq!(tlas["instance"][0]["blas"]["id"], 4);
    assert_eq!(tlas["instance"][0]["transform"][0][3], 10.0);
    assert_eq!(tlas["instance"][0]["mask"], 127);
    assert_eq!(tlas["instance"][0]["custom_index"], 5);
    let filtered_json = run_command(format!(
        "acceleration {quoted_capture} --event 2 --resource 5 --json"
    ));
    assert_eq!(filtered_json.code, 0, "{}", filtered_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&filtered_json.text).unwrap();
    assert_eq!(parsed["structures"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["structures"][0]["id"], 5);

    let filtered = run_command(format!(
        "acceleration {quoted_capture} --event 2 --resource 5"
    ));
    assert_eq!(filtered.code, 0, "{}", filtered.text);
    assert!(
        filtered.text.contains("structures 1\n"),
        "{}",
        filtered.text
    );
    assert!(filtered.text.contains("structure 5"), "{}", filtered.text);
    assert!(!filtered.text.contains("structure 4"), "{}", filtered.text);

    let obj = dir.path().join("scene.obj");
    let reply = run_command(format!(
        "acceleration {quoted_capture} --out {}",
        quoted(&obj)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("wrote "), "{}", reply.text);
    assert!(reply.text.contains(" obj"), "{}", reply.text);
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(text.contains("v 10 20 30\n"), "{text}");
    assert!(text.contains("v 11 20 30\n"), "{text}");
    assert!(text.contains("v 10 21 30\n"), "{text}");
    assert!(text.contains("f 1 2 3\n"), "{text}");

    let existing = run_command(format!(
        "acceleration {quoted_capture} --out {}",
        quoted(&obj)
    ));
    assert_eq!(existing.code, 1, "{}", existing.text);
    assert!(existing.text.contains("exists"), "{}", existing.text);
    let forced = run_command(format!(
        "acceleration {quoted_capture} --out {} --force",
        quoted(&obj)
    ));
    assert_eq!(forced.code, 0, "{}", forced.text);

    let local = dir.path().join("blas.obj");
    let reply = run_command(format!(
        "acceleration {quoted_capture} --resource 4 --out {}",
        quoted(&local)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    let text = std::fs::read_to_string(&local).unwrap();
    assert!(text.contains("v 0 0 0\n"), "{text}");
    assert!(text.contains("v 1 0 0\n"), "{text}");
    assert!(text.contains("v 0 1 0\n"), "{text}");
}

#[test]
fn direct3d_acceleration_reports_opacity_micromaps_and_exports_omm_triangles() {
    let dir = TempDir::new("d3d12-omm");
    let capture = dir.path().join("capture.lcap");
    let vertex = id(1);
    let input = id(2);
    let per_omm = id(3);
    let omm_index = id(4);
    let index = id(5);
    let blas = id(6);
    let tlas = id(7);
    let omm_array = id(8);
    let instances = id(9);
    let queue = id(10);
    let acceleration_flags = md::RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE;
    let index_data: Vec<u8> = [0u16, 1, 2]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: vertex,
            created: 1,
            resource: buffer(36, 0),
        },
        md::Record::Resource {
            id: input,
            created: 1,
            resource: buffer(64, 0),
        },
        md::Record::Resource {
            id: per_omm,
            created: 1,
            resource: buffer(16, 0),
        },
        md::Record::Resource {
            id: omm_index,
            created: 1,
            resource: buffer(12, 0),
        },
        md::Record::Resource {
            id: index,
            created: 1,
            resource: buffer(6, 0),
        },
        md::Record::Resource {
            id: blas,
            created: 1,
            resource: buffer(1024, acceleration_flags),
        },
        md::Record::Resource {
            id: tlas,
            created: 1,
            resource: buffer(1024, acceleration_flags),
        },
        md::Record::Resource {
            id: omm_array,
            created: 1,
            resource: buffer(1024, acceleration_flags),
        },
        md::Record::Resource {
            id: instances,
            created: 1,
            resource: buffer(64, 0),
        },
        md::Record::BufferAddress {
            resource: vertex,
            address: 0x1000,
        },
        md::Record::BufferAddress {
            resource: input,
            address: 0x2000,
        },
        md::Record::BufferAddress {
            resource: per_omm,
            address: 0x3000,
        },
        md::Record::BufferAddress {
            resource: omm_index,
            address: 0x4000,
        },
        md::Record::BufferAddress {
            resource: index,
            address: 0x4500,
        },
        md::Record::BufferAddress {
            resource: blas,
            address: 0x5000,
        },
        md::Record::BufferAddress {
            resource: tlas,
            address: 0x6000,
        },
        md::Record::BufferAddress {
            resource: omm_array,
            address: 0x7000,
        },
        md::Record::BufferAddress {
            resource: instances,
            address: 0x8000,
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: md::BufferAddress {
                                resource: omm_array,
                                offset: 0,
                            },
                            inputs: md::AccelerationStructureInputs::OpacityMicromapArray {
                                flags: 4,
                                histogram: vec![md::OmmHistogramEntry {
                                    count: 2,
                                    subdivision_level: 1,
                                    format: 1,
                                }],
                                input_buffer: Some(md::BufferAddress {
                                    resource: input,
                                    offset: 0,
                                }),
                                per_omm_descs: Some(md::BufferStride {
                                    address: md::BufferAddress {
                                        resource: per_omm,
                                        offset: 0,
                                    },
                                    stride: 8,
                                }),
                            },
                            source: None,
                            scratch: None,
                            postbuild: Vec::new(),
                        },
                    },
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: md::BufferAddress {
                                resource: blas,
                                offset: 0,
                            },
                            inputs: md::AccelerationStructureInputs::BottomLevel {
                                flags: 0,
                                descs_layout: 0,
                                geometries: vec![md::AccelerationStructureGeometry::OmmTriangles {
                                    flags: 0,
                                    triangles: md::TrianglesGeometry {
                                        transform: None,
                                        index_format: 57,
                                        vertex_format: 6,
                                        index_count: 3,
                                        vertex_count: 3,
                                        index_buffer: Some(md::BufferAddress {
                                            resource: index,
                                            offset: 0,
                                        }),
                                        vertex_buffer: Some(md::BufferStride {
                                            address: md::BufferAddress {
                                                resource: vertex,
                                                offset: 0,
                                            },
                                            stride: 12,
                                        }),
                                    },
                                    linkage: md::OmmLinkage {
                                        index_buffer: Some(md::BufferStride {
                                            address: md::BufferAddress {
                                                resource: omm_index,
                                                offset: 0,
                                            },
                                            stride: 4,
                                        }),
                                        index_format: 42,
                                        base_location: 2,
                                        array: Some(md::BufferAddress {
                                            resource: omm_array,
                                            offset: 0,
                                        }),
                                    },
                                }],
                            },
                            source: None,
                            scratch: None,
                            postbuild: Vec::new(),
                        },
                    },
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: md::BufferAddress {
                                resource: tlas,
                                offset: 0,
                            },
                            inputs: md::AccelerationStructureInputs::TopLevel {
                                flags: 0,
                                descs_layout: 0,
                                num_descs: 1,
                                instance_descs: Some(md::BufferAddress {
                                    resource: instances,
                                    offset: 0,
                                }),
                            },
                            source: None,
                            scratch: None,
                            postbuild: Vec::new(),
                        },
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: vertex,
            data: floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: index,
            data: index_data,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: instances,
            data: instance(0x5000),
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("acceleration {quoted_capture} --frame 1"));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        reply.text.starts_with("frame 1 structures 3\n"),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("structure 8 offset 0 kind opacity-micromap flags 4 event 1"),
        "{}",
        reply.text
    );
    assert!(
        reply.text.contains(
            "structure 6 offset 0 kind bottom flags 0 event 2 geometries 1 instances 0 primitives 1"
        ),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("geometry 0 omm-triangles flags 0 primitives 1"),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("geometry 0 omm indices 4@0 index-format U32_UINT base 2 array 8@0"),
        "{}",
        reply.text
    );
    let obj = dir.path().join("omm.obj");
    let exported = run_command(format!(
        "acceleration {quoted_capture} --out {}",
        quoted(&obj)
    ));
    assert_eq!(exported.code, 0, "{}", exported.text);
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(text.contains("v 10 20 30\n"), "{text}");
    assert!(text.contains("v 11 20 30\n"), "{text}");
    assert!(text.contains("f 1 2 3\n"), "{text}");
    let events = run_command(format!("events --calls {quoted_capture} --frame 1"));
    assert_eq!(events.code, 0, "{}", events.text);
    assert!(
        events.text.contains(
            "build-as omm histogram 1 flags 0x4 input #2@0 descs #3@0:8 -> #8@0 postbuild 0"
        ),
        "{}",
        events.text
    );
}
