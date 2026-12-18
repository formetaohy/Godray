use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_direct3d::file::{Capture, write};
use lampas_format::reader::Verification;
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
