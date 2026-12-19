use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::access_trace::{PlanOutcome, plan};
use lampas_metal::file::{self, Capture};
use lampas_model::metal as md;
use lampas_shader::metallib::fixture::{FixtureFunctionBitcode, library_with_bitcode};
use lampas_shader::trace::TraceStage;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-access-trace-{name}-{}-{sequence}",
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

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn commands() -> Vec<md::Command> {
    vec![
        md::Command::BeginCompute,
        md::Command::SetComputePipelineState(Some(id(3))),
        md::Command::SetComputeBuffer {
            index: 0,
            resource: Some(id(4)),
            offset: 0,
        },
        md::Command::DispatchThreadgroups {
            groups: [1, 1, 1],
            threads_per_threadgroup: [4, 1, 1],
        },
        md::Command::EndEncoding,
    ]
}

fn write_capture(path: &Path, library: md::Library, function_name: &str) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Resource {
            id: id(4),
            created: 1,
            resource: md::ResourceDesc {
                name: "output".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 64,
                    options: 0,
                }),
            },
        },
        md::Record::Library { id: id(1), library },
        md::Record::Function {
            id: id(2),
            function: md::Function {
                library: id(1),
                name: function_name.to_owned(),
            },
        },
        md::Record::ComputePipeline {
            id: id(3),
            desc: md::ComputePipelineDesc { function: id(2) },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: commands(),
        },
        md::Record::FrameEnd(1),
    ];
    file::write(path, &records).unwrap();
}

#[test]
fn metallib_access_trace_plans_instrument_the_air_entry() {
    let dir = TempDir::new("metallib");
    let path = dir.path().join("capture.lcap");
    let bitcode = lampas_shader::metallib::fixture::air_kernel_bitcode();
    let metallib = library_with_bitcode(&[FixtureFunctionBitcode {
        name: "main".to_owned(),
        program: 2,
        reflection: None,
        bitcode: Some(bitcode),
    }]);
    write_capture(
        &path,
        md::Library {
            source: false,
            data: metallib,
            library_type: 0,
            install_name: None,
            dynamic_libraries: Vec::new(),
            compile_options: Default::default(),
        },
        "main",
    );
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    let outcome = plan(&capture, 1, 4, TraceStage::Compute, 64).unwrap();
    let PlanOutcome::Instrumented(plan) = outcome else {
        panic!("expected instrumented access trace plan");
    };
    assert_eq!(plan.stage, TraceStage::Compute);
    assert!(plan.sites >= 1);
    assert_eq!(plan.buffer_index, 1);
    assert_eq!(plan.event, 4);
}

#[test]
fn source_access_trace_plans_msl_instrumentation() {
    let dir = TempDir::new("source");
    let path = dir.path().join("capture.lcap");
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(device float* output [[buffer(0)]], uint gid [[thread_position_in_grid]])
{
    output[gid] = 1.0;
}
"#;
    write_capture(
        &path,
        md::Library {
            source: true,
            data: source.as_bytes().to_vec(),
            library_type: 0,
            install_name: None,
            dynamic_libraries: Vec::new(),
            compile_options: Default::default(),
        },
        "shade",
    );
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    let outcome = plan(&capture, 1, 4, TraceStage::Compute, 64).unwrap();
    let PlanOutcome::Instrumented(plan) = outcome else {
        panic!("expected instrumented access trace plan");
    };
    assert_eq!(plan.sites, 1);
    assert_eq!(plan.buffer_index, 1);
    let lampas_metal::InstrumentedShader::Source(source) = &plan.instrumented else {
        panic!("expected source instrumentation");
    };
    assert!(source.contains("__lampas_access_trace::record"));
}

#[test]
fn access_trace_plan_reports_unresolved_metadata_only_library() {
    let dir = TempDir::new("metadata");
    let path = dir.path().join("capture.lcap");
    write_capture(
        &path,
        md::Library {
            source: false,
            data: Vec::new(),
            library_type: 1,
            install_name: Some("lib.metallib".to_owned()),
            dynamic_libraries: Vec::new(),
            compile_options: Default::default(),
        },
        "shade",
    );
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    let outcome = plan(&capture, 1, 4, TraceStage::Compute, 64).unwrap();
    assert!(matches!(outcome, PlanOutcome::Unresolved));
}
