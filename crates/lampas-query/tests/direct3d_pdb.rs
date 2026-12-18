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
    let text = lampas_query::adapter::direct3d::reflection_text(&capture, None);
    assert!(text.contains("name=Frame"), "{text}");
    assert!(text.contains("world"), "{text}");
    assert!(text.contains("offset"), "{text}");
    assert!(text.contains("color"), "{text}");
    assert!(text.contains("mode"), "{text}");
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
    let text = lampas_query::adapter::direct3d::reflection_text(&capture, None);
    assert!(text.contains("albedoTexture"), "{text}");
    assert!(text.contains("linearSampler"), "{text}");
    assert!(text.contains("world"), "{text}");
    assert!(text.contains("packed"), "{text}");
    assert!(text.contains("samples"), "{text}");
    assert!(text.contains("tail"), "{text}");
    assert!(text.contains("marker"), "{text}");
}
