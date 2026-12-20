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
            "lampas-query-stateobject-{name}-{}-{sequence}",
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

fn root_signature_blob(register: u32, space: u32, count: u32) -> Vec<u8> {
    let words: &[u32] = &[2, 1, 24, 0, 0, 0, 1, 0, 0x24, register, space, count];
    let mut blob = Vec::new();
    for word in words {
        blob.extend_from_slice(&word.to_le_bytes());
    }
    blob
}

fn table_content(identifier: &[u8; 32], words: &[u32]) -> Vec<u8> {
    let mut record = Vec::new();
    record.extend_from_slice(identifier);
    for word in words {
        record.extend_from_slice(&word.to_le_bytes());
    }
    record.resize(64, 0);
    record
}

fn library_blob() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/data/lib_closesthit.dxil"
    ))
    .expect("dxil library sample")
}

fn sample_records() -> (Vec<md::Record>, [u8; 32]) {
    let library = library_blob();
    let mut identifier = [0u8; 32];
    identifier[..8].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
    let blob = root_signature_blob(0, 0, 8);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "rays.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Runtime(md::RuntimeInfo {
            sdk_version: 621,
            library_path: "D3D12\\D3D12Core.dll".to_owned(),
        }),
        md::Record::RootSignature {
            id: id(4),
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: blob.clone(),
                library: None,
            },
        },
        md::Record::Resource {
            id: id(5),
            created: 1,
            resource: md::ResourceDesc {
                name: "table".to_owned(),
                heap: md::HeapType::Upload,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 256 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::StateObject {
            id: id(6),
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 1,
                    roots: Vec::new(),
                    subobjects: vec![
                        md::StateSubobject::DxilLibrary {
                            library,
                            exports: Vec::new(),
                        },
                        md::StateSubobject::LocalSerializedRootSignature { blob },
                        md::StateSubobject::SubobjectToExportsAssociation {
                            subobject: 1,
                            exports: vec!["myClosestHit".to_owned()],
                        },
                        md::StateSubobject::GlobalRootSignature {
                            root_signature: Some(id(4)),
                        },
                    ],
                },
            },
        },
        md::Record::StateObjectIdentifier(md::StateObjectIdentifier {
            state_object: id(6),
            kind: md::IdentifierKind::Shader,
            name: "myClosestHit".to_owned(),
            data: identifier.to_vec(),
        }),
        md::Record::Queue {
            id: id(20),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 10_000_000,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands: vec![
                    md::Command::SetStateObject {
                        state_object: Some(id(6)),
                    },
                    md::Command::SetComputeRootSignature {
                        root_signature: Some(id(4)),
                    },
                    md::Command::SetComputeRoot32BitConstants {
                        root_parameter: 0,
                        values: vec![0x3f80_0000, 0x4000_0000],
                        offset: 0,
                    },
                    md::Command::DispatchRays {
                        desc: md::DispatchRaysDesc {
                            ray_generation: Some(md::BufferRange {
                                address: md::BufferAddress {
                                    resource: id(5),
                                    offset: 0,
                                },
                                size: 64,
                            }),
                            miss: None,
                            hit_group: None,
                            callable: None,
                            width: 1,
                            height: 1,
                            depth: 1,
                        },
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(5),
            data: table_content(
                &identifier,
                &[
                    0x4040_0000,
                    0x4080_0000,
                    0x40a0_0000,
                    0x40c0_0000,
                    0x40e0_0000,
                    0x4100_0000,
                    0x4110_0000,
                    0x4120_0000,
                ],
            ),
        },
    ];
    (records, identifier)
}

fn descriptor_root_signature_blob(kind: u32, register: u32, space: u32) -> Vec<u8> {
    let words: &[u32] = &[2, 1, 24, 0, 0, 0, kind, 0, 36, register, space];
    let mut blob = Vec::new();
    for word in words {
        blob.extend_from_slice(&word.to_le_bytes());
    }
    blob
}

fn uav_library_blob() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/fixtures/lib_uav.dxil"
    ))
    .expect("dxil uav library sample")
}

#[test]
fn tracks_raytracing_program_resource_reads_and_writes() {
    let scratch = Scratch::new("ray-access");
    let blob = descriptor_root_signature_blob(4, 0, 0);
    let subobjects = vec![
        md::StateSubobject::DxilLibrary {
            library: uav_library_blob(),
            exports: Vec::new(),
        },
        md::StateSubobject::GlobalRootSignature {
            root_signature: Some(id(4)),
        },
    ];
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetComputeRootSignature {
            root_signature: Some(id(4)),
        },
        md::Command::SetComputeRootBufferView {
            root_parameter: 0,
            kind: md::RootBufferViewKind::UnorderedAccess,
            resource: id(5),
            offset: 0,
        },
        md::Command::DispatchRays {
            desc: md::DispatchRaysDesc {
                ray_generation: None,
                miss: None,
                hit_group: None,
                callable: None,
                width: 1,
                height: 1,
                depth: 1,
            },
        },
    ];
    let mut records = work_graph_records(subobjects, commands, [0u8; 32], None);
    for record in &mut records {
        if let md::Record::StateObject { state_object, .. } = record {
            state_object.desc.object_type = 1;
        }
    }
    records.insert(4, resource_buffer(id(5), 64));
    records.push(md::Record::RootSignature {
        id: id(4),
        root_signature: md::RootSignature {
            node_mask: 0,
            blob,
            library: None,
        },
    });
    let path = scratch.dir.join("ray-access.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let frame = lampas_query::adapter::direct3d::query_frame(&capture, 1);
    let event = frame
        .events
        .iter()
        .find(|event| event.id == 4)
        .expect("dispatch rays event");
    assert!(
        event
            .accesses
            .iter()
            .any(|access| access.resource == id(5)
                && access.access == lampas_query::Access::ReadWrite),
        "dispatch rays accesses: {:?}",
        event.accesses
    );
    let draw = lampas_query::adapter::direct3d::draw_text(&capture, 1, 4).unwrap();
    assert!(
        draw.contains("binding stage=ray generation kind=uav set=0 binding=0 resource=5"),
        "{draw}"
    );
}

#[test]
fn tracks_raytracing_cbuffer_read_accesses() {
    let scratch = Scratch::new("ray-read-access");
    let blob = descriptor_root_signature_blob(2, 0, 0);
    let subobjects = vec![
        md::StateSubobject::DxilLibrary {
            library: library_blob(),
            exports: Vec::new(),
        },
        md::StateSubobject::GlobalRootSignature {
            root_signature: Some(id(4)),
        },
    ];
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetComputeRootSignature {
            root_signature: Some(id(4)),
        },
        md::Command::SetComputeRootBufferView {
            root_parameter: 0,
            kind: md::RootBufferViewKind::ConstantBuffer,
            resource: id(5),
            offset: 0,
        },
        md::Command::DispatchRays {
            desc: md::DispatchRaysDesc {
                ray_generation: None,
                miss: None,
                hit_group: None,
                callable: None,
                width: 1,
                height: 1,
                depth: 1,
            },
        },
    ];
    let mut records = work_graph_records(subobjects, commands, [0u8; 32], None);
    for record in &mut records {
        if let md::Record::StateObject { state_object, .. } = record {
            state_object.desc.object_type = 1;
        }
    }
    records.insert(4, resource_buffer(id(5), 64));
    records.push(md::Record::RootSignature {
        id: id(4),
        root_signature: md::RootSignature {
            node_mask: 0,
            blob,
            library: None,
        },
    });
    let path = scratch.dir.join("ray-read-access.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let frame = lampas_query::adapter::direct3d::query_frame(&capture, 1);
    let event = frame
        .events
        .iter()
        .find(|event| event.id == 4)
        .expect("dispatch rays event");
    assert!(
        event
            .accesses
            .iter()
            .any(|access| access.resource == id(5) && access.access == lampas_query::Access::Read),
        "dispatch rays accesses: {:?}",
        event.accesses
    );
}

#[test]
fn decodes_state_object_global_root_constants() {
    let scratch = Scratch::new("constants");
    let (records, _) = sample_records();
    let path = scratch.dir.join("rays.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::constants_text(&capture, 1, 4, None, &[]).unwrap();
    assert!(text.contains("kind=rootConstants"), "{text}");
    assert!(text.contains("name=Constants"), "{text}");
    assert!(text.contains("value=(1.0,2.0"), "{text}");
}

fn node_library() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/fixtures/stripped_node_library.dxil"
    ))
    .expect("dxil node library sample")
}

fn node_pdb() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/fixtures/stripped_node_library.pdb"
    ))
    .expect("dxil node pdb sample")
}

fn work_graph_records(
    subobjects: Vec<md::StateSubobject>,
    commands: Vec<md::Command>,
    identifier: [u8; 32],
    content: Option<(ObjectId, Vec<u8>)>,
) -> Vec<md::Record> {
    let mut records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "graph.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Runtime(md::RuntimeInfo {
            sdk_version: 621,
            library_path: "D3D12\\D3D12Core.dll".to_owned(),
        }),
        md::Record::DebugFile(md::DebugFile {
            path: "stripped_node_library.pdb".to_owned(),
            data: node_pdb(),
        }),
        md::Record::StateObject {
            id: id(6),
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 4,
                    roots: Vec::new(),
                    subobjects,
                },
            },
        },
        md::Record::StateObjectIdentifier(md::StateObjectIdentifier {
            state_object: id(6),
            kind: md::IdentifierKind::Program,
            name: "Graph".to_owned(),
            data: identifier.to_vec(),
        }),
        md::Record::Queue {
            id: id(20),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 10_000_000,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands,
            },
        },
        md::Record::FrameEnd(1),
    ];
    if let Some((resource, data)) = content {
        records.push(md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource,
            data,
        });
    }
    records
}

fn resource_buffer(id_value: ObjectId, size: u64) -> md::Record {
    md::Record::Resource {
        id: id_value,
        created: 1,
        resource: md::ResourceDesc {
            name: "buffer".to_owned(),
            heap: md::HeapType::Upload,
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
    }
}

fn node_overrides(
    new_name: &str,
    local_root_arguments_table_index: Option<u32>,
) -> md::NodeOverrides {
    md::NodeOverrides {
        local_root_arguments_table_index,
        program_entry: None,
        new_name: Some(md::NodeId {
            name: new_name.to_owned(),
            array_index: 0,
        }),
        share_input_of: None,
        dispatch_grid: None,
        max_dispatch_grid: None,
        output_overrides: Vec::new(),
    }
}

fn dispatch_graph() -> md::Command {
    md::Command::DispatchGraph {
        input: md::DispatchGraphInput::NodeCpu(md::NodeCpuInput {
            entrypoint_index: 0,
            num_records: 1,
            record_stride: 0,
            records: Vec::new(),
        }),
    }
}

fn work_graph_node(shader: &str, overrides: md::NodeOverrides) -> md::WorkGraphNode {
    md::WorkGraphNode {
        node_type: 0,
        shader: shader.to_owned(),
        overrides_type: 1,
        overrides,
    }
}

#[test]
fn decodes_work_graph_global_root_constants() {
    let scratch = Scratch::new("workgraph-global");
    let identifier = [0x51u8; 32];
    let blob = root_signature_blob(0, 0, 6);
    let subobjects = vec![
        md::StateSubobject::DxilLibrary {
            library: node_library(),
            exports: Vec::new(),
        },
        md::StateSubobject::GlobalSerializedRootSignature { blob: blob.clone() },
        md::StateSubobject::WorkGraph {
            program_name: "Graph".to_owned(),
            flags: 0,
            entrypoints: vec![md::NodeId {
                name: "main".to_owned(),
                array_index: 0,
            }],
            nodes: Vec::new(),
        },
    ];
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetProgram {
            program: md::SetProgram::WorkGraph {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [0x51; 4],
                },
                flags: 0,
                backing_memory: None,
                node_local_root_arguments_table: None,
            },
        },
        md::Command::SetComputeRootSignature {
            root_signature: Some(id(4)),
        },
        md::Command::SetComputeRoot32BitConstants {
            root_parameter: 0,
            values: vec![
                0x3f80_0000,
                0x4000_0000,
                0x4040_0000,
                0x4080_0000,
                0x40a0_0000,
                0x40c0_0000,
            ],
            offset: 0,
        },
        dispatch_graph(),
    ];
    let mut records = work_graph_records(subobjects, commands, identifier, None);
    records.push(md::Record::RootSignature {
        id: id(4),
        root_signature: md::RootSignature {
            node_mask: 0,
            blob,
            library: None,
        },
    });
    let path = scratch.dir.join("graph.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::constants_text(&capture, 1, 5, None, &[]).unwrap();
    assert!(text.contains("stage=node"), "{text}");
    assert!(text.contains("node=main"), "{text}");
    assert!(text.contains("kind=rootConstants name=Frame"), "{text}");
    assert!(text.contains("value=(1.0,2.0,3.0,4.0)"), "{text}");
    assert!(text.contains("value=(5.0,6.0"), "{text}");
}

#[test]
fn decodes_work_graph_node_local_root_argument_rows() {
    let scratch = Scratch::new("workgraph-local");
    let identifier = [0x62u8; 32];
    let blob = root_signature_blob(0, 0, 6);
    let subobjects = vec![
        md::StateSubobject::DxilLibrary {
            library: node_library(),
            exports: Vec::new(),
        },
        md::StateSubobject::LocalSerializedRootSignature { blob: blob.clone() },
        md::StateSubobject::SubobjectToExportsAssociation {
            subobject: 1,
            exports: vec!["main".to_owned()],
        },
        md::StateSubobject::WorkGraph {
            program_name: "Graph".to_owned(),
            flags: 0,
            entrypoints: Vec::new(),
            nodes: vec![
                work_graph_node("main", node_overrides("First", None)),
                work_graph_node("main", node_overrides("Second", Some(3))),
            ],
        },
    ];
    let mut content = vec![0u8; 160];
    let words =
        |values: &[u32]| -> Vec<u8> { values.iter().flat_map(|word| word.to_le_bytes()).collect() };
    content[0..24].copy_from_slice(&words(&[
        0x3f80_0000,
        0x4000_0000,
        0x4040_0000,
        0x4080_0000,
        0x40a0_0000,
        0x40c0_0000,
    ]));
    content[96..120].copy_from_slice(&words(&[
        0x4120_0000,
        0x4140_0000,
        0x4160_0000,
        0x4180_0000,
        0x41a0_0000,
        0x41c0_0000,
    ]));
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetProgram {
            program: md::SetProgram::WorkGraph {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [0x62; 4],
                },
                flags: 0,
                backing_memory: None,
                node_local_root_arguments_table: Some(md::BufferRangeStride {
                    address: md::BufferAddress {
                        resource: id(5),
                        offset: 0,
                    },
                    size: 160,
                    stride: 32,
                }),
            },
        },
        dispatch_graph(),
    ];
    let mut records = work_graph_records(subobjects, commands, identifier, Some((id(5), content)));
    records.insert(4, resource_buffer(id(5), 160));
    let path = scratch.dir.join("graph-local.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::constants_text(&capture, 1, 3, None, &[]).unwrap();
    assert!(text.contains("stage=node"), "{text}");
    assert!(text.contains("node=First[0]"), "{text}");
    assert!(text.contains("node=Second[0]"), "{text}");
    assert!(text.contains("value=(1.0,2.0,3.0,4.0)"), "{text}");
    assert!(text.contains("value=(10.0,12.0,14.0,16.0)"), "{text}");
    assert!(text.contains("value=(20.0,24.0)"), "{text}");
    assert!(
        !text.contains("value=(1.0,2.0,3.0,4.0) node=Second[0]"),
        "{text}"
    );
}

#[test]
fn decodes_work_graph_graphics_state_global_constants() {
    let scratch = Scratch::new("workgraph-graphics");
    let identifier = [0x73u8; 32];
    let blob = root_signature_blob(0, 0, 6);
    let subobjects = vec![
        md::StateSubobject::StateObjectConfig { flags: 0x40 },
        md::StateSubobject::DxilLibrary {
            library: node_library(),
            exports: Vec::new(),
        },
        md::StateSubobject::GlobalSerializedRootSignature { blob: blob.clone() },
        md::StateSubobject::WorkGraph {
            program_name: "Graph".to_owned(),
            flags: 0,
            entrypoints: Vec::new(),
            nodes: vec![work_graph_node("main", node_overrides("Entry", None))],
        },
    ];
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetProgram {
            program: md::SetProgram::WorkGraph {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [0x73; 4],
                },
                flags: 0,
                backing_memory: None,
                node_local_root_arguments_table: None,
            },
        },
        md::Command::SetGraphicsRootSignature {
            root_signature: Some(id(4)),
        },
        md::Command::SetGraphicsRoot32BitConstants {
            root_parameter: 0,
            values: vec![
                0x4200_0000,
                0x4220_0000,
                0x4240_0000,
                0x4260_0000,
                0x4280_0000,
                0x42a0_0000,
            ],
            offset: 0,
        },
        dispatch_graph(),
    ];
    let mut records = work_graph_records(subobjects, commands, identifier, None);
    records.push(md::Record::RootSignature {
        id: id(4),
        root_signature: md::RootSignature {
            node_mask: 0,
            blob,
            library: None,
        },
    });
    let path = scratch.dir.join("graph-graphics.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::constants_text(&capture, 1, 5, None, &[]).unwrap();
    assert!(text.contains("node=Entry[0]"), "{text}");
    assert!(text.contains("value=(32.0,40.0,48.0,56.0)"), "{text}");
    assert!(text.contains("value=(64.0,80.0)"), "{text}");
}

#[test]
fn decodes_state_object_local_record_constants() {
    let scratch = Scratch::new("local");
    let (records, _) = sample_records();
    let path = scratch.dir.join("rays-local.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::constants_text(&capture, 1, 4, None, &[]).unwrap();
    assert!(text.contains("value=(3.0,4.0,5.0,6.0)"), "{text}");
    assert!(
        text.contains("[(7.0,?,?,?),(8.0,?,?,?),(9.0,?,?,?),(10.0,?,?,?)]"),
        "{text}"
    );
}

#[test]
fn decodes_generic_state_object_program_constants_and_draw_bindings() {
    let scratch = Scratch::new("generic-program");
    let program_identifier = md::ProgramIdentifier {
        opaque_data: [0x44; 4],
    };
    let mut identifier = [0u8; 32];
    for (chunk, word) in identifier
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(program_identifier.opaque_data)
    {
        *chunk = word.to_le_bytes();
    }
    let blob = root_signature_blob(0, 0, 8);
    let subobjects = vec![
        md::StateSubobject::DxilLibrary {
            library: library_blob(),
            exports: Vec::new(),
        },
        md::StateSubobject::GlobalSerializedRootSignature { blob: blob.clone() },
        md::StateSubobject::GenericProgram {
            program_name: "Graph".to_owned(),
            exports: vec!["myClosestHit".to_owned()],
            subobjects: Vec::new(),
        },
    ];
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetProgram {
            program: md::SetProgram::GenericPipeline { program_identifier },
        },
        md::Command::SetComputeRootSignature {
            root_signature: Some(id(4)),
        },
        md::Command::SetComputeRoot32BitConstants {
            root_parameter: 0,
            values: vec![0x3f80_0000, 0x4000_0000, 0x4040_0000, 0x4080_0000],
            offset: 0,
        },
        md::Command::DrawInstanced {
            vertex_count_per_instance: 3,
            instance_count: 1,
            start_vertex_location: 0,
            start_instance_location: 0,
        },
    ];
    let mut records = work_graph_records(subobjects, commands, identifier, None);
    records.push(md::Record::RootSignature {
        id: id(4),
        root_signature: md::RootSignature {
            node_mask: 0,
            blob,
            library: None,
        },
    });
    let path = scratch.dir.join("generic.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::constants_text(&capture, 1, 5, None, &[]).unwrap();
    assert!(text.contains("stage=\"closest hit\""), "{text}");
    assert!(text.contains("kind=rootConstants"), "{text}");
    assert!(text.contains("value=(1.0,2.0,3.0,4.0)"), "{text}");
    let draw = lampas_query::adapter::direct3d::draw_text(&capture, 1, 5).unwrap();
    assert!(draw.contains("state-object-program"), "{draw}");
    assert!(
        draw.contains("binding stage=closest hit kind=cbuffer set=0 binding=0"),
        "{draw}"
    );
    assert!(draw.contains("root=0 constants="), "{draw}");
}

#[test]
fn draws_work_graph_node_bindings_and_local_root_records() {
    let scratch = Scratch::new("workgraph-draw");
    let identifier = [0x62u8; 32];
    let blob = root_signature_blob(0, 0, 6);
    let subobjects = vec![
        md::StateSubobject::DxilLibrary {
            library: node_library(),
            exports: Vec::new(),
        },
        md::StateSubobject::LocalSerializedRootSignature { blob: blob.clone() },
        md::StateSubobject::SubobjectToExportsAssociation {
            subobject: 1,
            exports: vec!["main".to_owned()],
        },
        md::StateSubobject::WorkGraph {
            program_name: "Graph".to_owned(),
            flags: 0,
            entrypoints: Vec::new(),
            nodes: vec![
                work_graph_node("main", node_overrides("First", None)),
                work_graph_node("main", node_overrides("Second", Some(3))),
            ],
        },
    ];
    let mut content = vec![0u8; 160];
    let words =
        |values: &[u32]| -> Vec<u8> { values.iter().flat_map(|word| word.to_le_bytes()).collect() };
    content[0..24].copy_from_slice(&words(&[
        0x3f80_0000,
        0x4000_0000,
        0x4040_0000,
        0x4080_0000,
        0x40a0_0000,
        0x40c0_0000,
    ]));
    content[96..120].copy_from_slice(&words(&[
        0x4120_0000,
        0x4140_0000,
        0x4160_0000,
        0x4180_0000,
        0x41a0_0000,
        0x41c0_0000,
    ]));
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetProgram {
            program: md::SetProgram::WorkGraph {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [0x62; 4],
                },
                flags: 0,
                backing_memory: None,
                node_local_root_arguments_table: Some(md::BufferRangeStride {
                    address: md::BufferAddress {
                        resource: id(5),
                        offset: 0,
                    },
                    size: 160,
                    stride: 32,
                }),
            },
        },
        dispatch_graph(),
    ];
    let mut records = work_graph_records(subobjects, commands, identifier, Some((id(5), content)));
    records.insert(4, resource_buffer(id(5), 160));
    let path = scratch.dir.join("graph-draw.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let draw = lampas_query::adapter::direct3d::draw_text(&capture, 1, 3).unwrap();
    assert!(draw.contains("state-object-workgraph"), "{draw}");
    assert!(
        draw.contains("stage=node kind=cbuffer set=0 binding=0"),
        "{draw}"
    );
    assert!(draw.contains("node=First[0]"), "{draw}");
    assert!(draw.contains("node=Second[0]"), "{draw}");
    assert!(
        draw.contains("local-root-parameter node=First[0] index=0 visibility=all kind=constants"),
        "{draw}"
    );
    assert!(draw.contains("local-root=0 constants="), "{draw}");
}

#[test]
fn draws_mlir_program_bindings() {
    let scratch = Scratch::new("mlir-draw");
    let mut identifier = [0u8; 32];
    for (chunk, word) in identifier
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip([0x44u64; 4])
    {
        *chunk = word.to_le_bytes();
    }
    let subobjects = vec![md::StateSubobject::MlirProgram {
        program_name: "Graph".to_owned(),
        bytecode: vec![1, 2, 3],
    }];
    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(6)),
        },
        md::Command::SetProgram {
            program: md::SetProgram::MlirProgram {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [0x44; 4],
                },
                flags: 2,
            },
        },
        md::Command::DispatchGraph {
            input: md::DispatchGraphInput::MlirProgram(vec![
                md::MlirProgramBinding {
                    bind_point_index: 0,
                    flags: 0,
                    value: md::MlirProgramBindingValue::GpuVirtualAddress(md::BufferRange {
                        address: md::BufferAddress {
                            resource: id(5),
                            offset: 8,
                        },
                        size: 32,
                    }),
                },
                md::MlirProgramBinding {
                    bind_point_index: 1,
                    flags: 1,
                    value: md::MlirProgramBindingValue::GpuDescriptor(md::DescriptorRef {
                        heap: id(9),
                        index: 0,
                    }),
                },
                md::MlirProgramBinding {
                    bind_point_index: 2,
                    flags: 0,
                    value: md::MlirProgramBindingValue::Cpu(vec![1, 2, 3, 4]),
                },
            ]),
        },
    ];
    let mut records = work_graph_records(subobjects, commands, identifier, None);
    records.insert(4, resource_buffer(id(5), 256));
    records.insert(
        5,
        md::Record::DescriptorHeap {
            id: id(9),
            heap: md::DescriptorHeapDesc {
                heap_type: 0,
                num_descriptors: 4,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
    );
    records.insert(
        6,
        md::Record::Descriptor {
            frame: 1,
            heap: id(9),
            index: 0,
            descriptor: md::Descriptor::ConstantBufferView {
                buffer: Some(id(5)),
                offset: 16,
                size: 64,
            },
        },
    );
    let path = scratch.dir.join("mlir-draw.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let draw = lampas_query::adapter::direct3d::draw_text(&capture, 1, 3).unwrap();
    assert!(
        draw.contains("mlir-program program=Graph flags=0x2 bindings=3"),
        "{draw}"
    );
    assert!(
        draw.contains(
            "binding stage=compute kind=uav set=0 binding=0 resource=5 offset=8 size=32 name=bindPoint0 mlir=gpuVirtualAddress"
        ),
        "{draw}"
    );
    assert!(
        draw.contains(
            "binding stage=compute kind=cbuffer set=0 binding=1 resource=5 offset=16 size=64 name=bindPoint1 mlir=gpuDescriptor descriptor=#9:0 flags=0x1"
        ),
        "{draw}"
    );
    assert!(
        draw.contains(
            "binding stage=compute kind=cpu set=0 binding=2 resource=- offset=0 size=4 name=bindPoint2 mlir=cpu bytes=4"
        ),
        "{draw}"
    );
    let error = lampas_query::adapter::direct3d::constants_text(&capture, 1, 3, None, &[])
        .expect_err("MLIR program constants are unavailable");
    assert!(
        error.to_string().contains("compiled by the driver"),
        "{error}"
    );
}

#[test]
fn draws_raytracing_state_object_local_root_signature() {
    let scratch = Scratch::new("ray-draw");
    let (mut records, _) = sample_records();
    for record in &mut records {
        match record {
            md::Record::StateObject { state_object, .. } => {
                state_object.desc.subobjects.retain(|subobject| {
                    !matches!(subobject, md::StateSubobject::GlobalRootSignature { .. })
                });
            }
            md::Record::Submission {
                submission: md::Submission::Execute { commands, .. },
                ..
            } => {
                commands.retain(|command| {
                    matches!(
                        command,
                        md::Command::SetStateObject { .. } | md::Command::DispatchRays { .. }
                    )
                });
            }
            _ => {}
        }
    }
    let path = scratch.dir.join("ray-draw.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let draw = lampas_query::adapter::direct3d::draw_text(&capture, 1, 2).unwrap();
    assert!(draw.contains("state-object-raytracing"), "{draw}");
    assert!(
        draw.contains("binding stage=closest hit kind=cbuffer set=0 binding=0"),
        "{draw}"
    );
    assert!(
        draw.contains(
            "local-root-parameter export=myClosestHit index=0 visibility=all kind=constants"
        ),
        "{draw}"
    );
    assert!(draw.contains("local-root=0 constants="), "{draw}");
}
