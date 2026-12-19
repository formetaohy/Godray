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
            "lampas-query-pdb-{name}-{}-{sequence}",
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

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../lampas-shader/tests/fixtures")
        .join(name)
}

#[test]
fn direct3d_reflection_loads_pdb_next_to_capture() {
    let scratch = Scratch::new("reflection");
    let dxil = std::fs::read(fixture("debug_cbuffer.dxil")).unwrap();
    std::fs::copy(
        fixture("debug_cbuffer_stripped.pdb"),
        scratch.dir.join("debug_cbuffer_stripped.pdb"),
    )
    .unwrap();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Pipeline {
            id: ObjectId::from_raw(7),
            pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
                root_signature: None,
                cs: dxil,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
    ];
    let path = scratch.dir.join("probe.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
    assert!(text.contains("name=Frame"), "{text}");
    assert!(text.contains("world"), "{text}");
    assert!(text.contains("offset"), "{text}");
    assert!(text.contains("color"), "{text}");
    assert!(text.contains("mode"), "{text}");
}

#[test]
fn direct3d_reflection_finds_nested_pdb_next_to_capture() {
    let scratch = Scratch::new("nested");
    let dxil = std::fs::read(fixture("debug_cbuffer.dxil")).unwrap();
    let nested = scratch.dir.join("symbols").join("deep");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::copy(
        fixture("debug_cbuffer_stripped.pdb"),
        nested.join("debug_cbuffer_stripped.pdb"),
    )
    .unwrap();
    let records = pipeline_capture_records(dxil);
    let path = scratch.dir.join("probe.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
    assert!(text.contains("name=Frame"), "{text}");
    assert!(text.contains("world"), "{text}");
}

#[test]
fn direct3d_reflection_search_directory_restores_layout() {
    let scratch = Scratch::new("search");
    let dxil = std::fs::read(fixture("debug_cbuffer.dxil")).unwrap();
    let symbols = scratch.dir.join("external-symbols");
    let nested = symbols.join("build").join("shaders");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::copy(
        fixture("debug_cbuffer_stripped.pdb"),
        nested.join("debug_cbuffer_stripped.pdb"),
    )
    .unwrap();
    let capture_dir = scratch.dir.join("captures");
    std::fs::create_dir_all(&capture_dir).unwrap();
    let records = pipeline_capture_records(dxil);
    let path = capture_dir.join("probe.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let inferred = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
    assert!(inferred.contains("member0"), "{inferred}");
    let restored = lampas_query::adapter::direct3d::reflection_text(
        &capture,
        None,
        std::slice::from_ref(&symbols),
    );
    assert!(restored.contains("name=Frame"), "{restored}");
    assert!(restored.contains("world"), "{restored}");
}

#[test]
fn direct3d_reflection_uses_embedded_pdb_without_sidecar() {
    let scratch = Scratch::new("embedded");
    let dxil = std::fs::read(fixture("debug_cbuffer.dxil")).unwrap();
    let pdb = std::fs::read(fixture("debug_cbuffer_stripped.pdb")).unwrap();
    let mut records = pipeline_capture_records(dxil);
    records.push(md::Record::DebugFile(md::DebugFile {
        path: "debug_cbuffer_stripped.pdb".to_owned(),
        data: pdb,
    }));
    let path = scratch.dir.join("probe.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
    assert!(text.contains("name=Frame"), "{text}");
    assert!(text.contains("world"), "{text}");
}

#[test]
fn direct3d_capture_embeds_sidecar_pdb_from_search_directories() {
    let scratch = Scratch::new("embed");
    let dxil = std::fs::read(fixture("debug_cbuffer.dxil")).unwrap();
    let symbols = scratch.dir.join("pdb-root");
    let nested = symbols.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::copy(
        fixture("debug_cbuffer_stripped.pdb"),
        nested.join("debug_cbuffer_stripped.pdb"),
    )
    .unwrap();
    let records = pipeline_capture_records(dxil);
    let path = scratch.dir.join("probe.lcap");
    write(&path, &records).unwrap();
    lampas_direct3d::debug::embed_in_capture(&path, std::slice::from_ref(&symbols)).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert!(
        capture
            .debug_files
            .contains_key("debug_cbuffer_stripped.pdb")
    );
    let text = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
    assert!(text.contains("name=Frame"), "{text}");
    assert!(text.contains("world"), "{text}");
}

fn state_object_capture_records(library: Vec<u8>, pdb: &[u8], pdb_name: &str) -> Vec<md::Record> {
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::DebugFile(md::DebugFile {
            path: pdb_name.to_owned(),
            data: pdb.to_vec(),
        }),
        md::Record::StateObject {
            id: ObjectId::from_raw(6),
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 1,
                    roots: Vec::new(),
                    subobjects: vec![md::StateSubobject::DxilLibrary {
                        library,
                        exports: Vec::new(),
                    }],
                },
            },
        },
    ]
}

fn root_constants_signature(register: u32, space: u32, count: u32) -> Vec<u8> {
    let words: &[u32] = &[2, 1, 24, 0, 0, 0, 1, 0, 0x24, register, space, count];
    let mut blob = Vec::new();
    for word in words {
        blob.extend_from_slice(&word.to_le_bytes());
    }
    blob
}

#[test]
fn direct3d_state_object_constants_use_sidecar_pdb_layouts() {
    let scratch = Scratch::new("state-constants");
    let library = std::fs::read(fixture("stripped_library.dxil")).unwrap();
    let pdb = std::fs::read(fixture("stripped_library.pdb")).unwrap();
    let identifier = [0x42u8; 32];
    let mut record = identifier.to_vec();
    for word in 0..8u32 {
        record.extend_from_slice(&(0x3f80_0000 + word).to_le_bytes());
    }
    record.resize(64, 0);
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
        md::Record::DebugFile(md::DebugFile {
            path: "stripped_library.pdb".to_owned(),
            data: pdb,
        }),
        md::Record::RootSignature {
            id: ObjectId::from_raw(4),
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: root_constants_signature(0, 1, 20),
                library: None,
            },
        },
        md::Record::Resource {
            id: ObjectId::from_raw(5),
            created: 1,
            resource: md::ResourceDesc {
                name: "rays".to_owned(),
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
            id: ObjectId::from_raw(6),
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
                        md::StateSubobject::GlobalRootSignature {
                            root_signature: Some(ObjectId::from_raw(4)),
                        },
                    ],
                },
            },
        },
        md::Record::StateObjectIdentifier(md::StateObjectIdentifier {
            state_object: ObjectId::from_raw(6),
            kind: md::IdentifierKind::Shader,
            name: "main".to_owned(),
            data: identifier.to_vec(),
        }),
        md::Record::Queue {
            id: ObjectId::from_raw(20),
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
                queue: ObjectId::from_raw(20),
                commands: vec![
                    md::Command::SetStateObject {
                        state_object: Some(ObjectId::from_raw(6)),
                    },
                    md::Command::SetComputeRootSignature {
                        root_signature: Some(ObjectId::from_raw(4)),
                    },
                    md::Command::SetComputeRoot32BitConstants {
                        root_parameter: 0,
                        values: (0..20u32)
                            .map(|index| if index == 0 { 0x3f80_0000 } else { 0 })
                            .collect(),
                        offset: 0,
                    },
                    md::Command::DispatchRays {
                        desc: md::DispatchRaysDesc {
                            ray_generation: Some(md::BufferRange {
                                address: md::BufferAddress {
                                    resource: ObjectId::from_raw(5),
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
            resource: ObjectId::from_raw(5),
            data: record,
        },
    ];
    let path = scratch.dir.join("rays.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::constants_text(&capture, 1, 4, None, &[]).unwrap();
    assert!(text.contains("name=Frame"), "{text}");
    assert!(text.contains("world"), "{text}");
    assert!(text.contains("uv"), "{text}");
    assert!(text.contains("1.0"), "{text}");
}

#[test]
fn direct3d_state_object_libraries_restore_sidecar_pdb_layouts() {
    for (library_name, pdb_name) in [
        ("stripped_library.dxil", "stripped_library.pdb"),
        ("stripped_node_library.dxil", "stripped_node_library.pdb"),
    ] {
        let scratch = Scratch::new("state-pdb");
        let library = std::fs::read(fixture(library_name)).unwrap();
        let pdb = std::fs::read(fixture(pdb_name)).unwrap();
        let without = state_object_capture_records(library.clone(), &[], pdb_name);
        let path = scratch.dir.join("without.lcap");
        write(&path, &without).unwrap();
        let capture = Capture::load(&path, Verification::Complete).unwrap();
        let inferred = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
        assert!(inferred.contains("member0"), "{inferred}");
        assert!(!inferred.contains("world"), "{inferred}");
        assert!(!inferred.contains("scale"), "{inferred}");

        let records = state_object_capture_records(library, &pdb, pdb_name);
        let path = scratch.dir.join("with.lcap");
        write(&path, &records).unwrap();
        let capture = Capture::load(&path, Verification::Complete).unwrap();
        let restored = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
        if library_name == "stripped_library.dxil" {
            assert!(restored.contains("state:6:library:0"), "{restored}");
            assert!(restored.contains("ray generation"), "{restored}");
            assert!(restored.contains("name=Frame"), "{restored}");
            assert!(restored.contains("world"), "{restored}");
            assert!(restored.contains("uv"), "{restored}");
        } else {
            assert!(restored.contains("state:6:library:0"), "{restored}");
            assert!(restored.contains("node"), "{restored}");
            assert!(restored.contains("name=Frame"), "{restored}");
            assert!(restored.contains("scale"), "{restored}");
            assert!(restored.contains("offset"), "{restored}");
        }
    }
}

fn pipeline_capture_records(dxil: Vec<u8>) -> Vec<md::Record> {
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Pipeline {
            id: ObjectId::from_raw(7),
            pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
                root_signature: None,
                cs: dxil,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
    ]
}

#[test]
fn direct3d11_shaders_view_exposes_source_language_source_and_line_table() {
    use lampas_direct3d::d3d11::{Capture as Capture11, write as write11};
    use lampas_model::direct3d11 as md11;

    let scratch = Scratch::new("shader-debug");
    let bytecode = std::fs::read(fixture("dxbc_debug_stripped.cso")).unwrap();
    let name = lampas_shader::direct3d::debug_path(&bytecode).expect("DXBC debug path");
    let pdb = std::fs::read(fixture("dxbc_debug.pdb")).unwrap();
    let records = vec![
        md11::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md11::Record::Shader {
            id: ObjectId::from_raw(5),
            shader: md11::Shader {
                stage: md11::ShaderStage::Pixel,
                bytecode,
                stream_output: None,
                class_linkage: None,
            },
        },
        md11::Record::DebugFile(lampas_model::direct3d::DebugFile {
            path: name,
            data: pdb,
        }),
    ];
    let path = scratch.dir.join("probe11.lcap");
    write11(&path, &records).unwrap();
    let capture = Capture11::load(&path, Verification::Complete).unwrap();
    let view = lampas_query::adapter::direct3d11::shaders_view(&capture);
    let json = serde_json::to_value(&view).unwrap();
    let shader = &json["shaders"][0];
    assert_eq!(shader["language"], "hlsl");
    assert!(
        shader["source"]
            .as_str()
            .is_some_and(|source| source.contains("cbuffer Frame")),
        "{shader}"
    );
    let table = shader["line_table"].as_array().expect("line table");
    assert_eq!(table.len(), 25);
    assert_eq!(table[0]["offset"], 0xa8);
    assert_eq!(table[0]["line"], 24);
    assert_eq!(table[0]["column"], 5);
    assert!(
        table[0]["file"]
            .as_str()
            .is_some_and(|file| file.ends_with("dxbc_debug_probe.hlsl")),
        "{shader}"
    );
}

#[test]
fn direct3d11_reflection_uses_embedded_pdb_without_sidecar() {
    use lampas_direct3d::d3d11::{Capture as Capture11, write as write11};
    use lampas_model::direct3d11 as md11;

    let scratch = Scratch::new("d3d11");
    let bytecode = std::fs::read(fixture("dxbc_debug_stripped.cso")).unwrap();
    let path = lampas_shader::direct3d::debug_path(&bytecode).expect("DXBC debug path");
    let pdb = std::fs::read(fixture("dxbc_debug.pdb")).unwrap();
    let records = vec![
        md11::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md11::Record::Shader {
            id: ObjectId::from_raw(5),
            shader: md11::Shader {
                stage: md11::ShaderStage::Pixel,
                bytecode,
                stream_output: None,
                class_linkage: None,
            },
        },
        md11::Record::DebugFile(lampas_model::direct3d::DebugFile { path, data: pdb }),
    ];
    let path = scratch.dir.join("probe11.lcap");
    write11(&path, &records).unwrap();
    let capture = Capture11::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d11::reflection_text(&capture, None, &[]);
    assert!(text.contains("albedoTexture"), "{text}");
    assert!(text.contains("linearSampler"), "{text}");
    assert!(text.contains("world"), "{text}");
}

#[test]
fn direct3d_reflection_restores_dxbc_spdb_layout() {
    let scratch = Scratch::new("dxbc");
    let bytecode = std::fs::read(fixture("dxbc_debug_embedded.cso")).unwrap();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Pipeline {
            id: ObjectId::from_raw(8),
            pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
                root_signature: None,
                cs: bytecode,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
    ];
    let path = scratch.dir.join("probe.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::reflection_text(&capture, None, &[]);
    assert!(text.contains("albedoTexture"), "{text}");
    assert!(text.contains("linearSampler"), "{text}");
    assert!(text.contains("world"), "{text}");
    assert!(text.contains("packed"), "{text}");
    assert!(text.contains("samples"), "{text}");
    assert!(text.contains("tail"), "{text}");
    assert!(text.contains("marker"), "{text}");
}
