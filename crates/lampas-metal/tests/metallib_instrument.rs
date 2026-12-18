use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::file::{self, Capture};
use lampas_metal::{InstrumentedShader, instrumentation, trace};
use lampas_model::metal as md;
use lampas_shader::metallib::container::Library;
use lampas_shader::metallib::fixture::{FixtureFunctionBitcode, library_with_bitcode};
use lampas_shader::trace::{Invocation, TraceStage};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-metallib-{name}-{}-{sequence}",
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

fn write_capture(path: &Path) {
    let bitcode = lampas_shader::metallib::fixture::air_kernel_bitcode();
    let metallib = library_with_bitcode(&[FixtureFunctionBitcode {
        name: "main".to_owned(),
        program: 2,
        reflection: None,
        bitcode: Some(bitcode),
    }]);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Library {
            id: id(1),
            library: md::Library {
                source: false,
                data: metallib,
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(2),
            function: md::Function {
                library: id(1),
                name: "main".to_owned(),
            },
        },
        md::Record::ComputePipeline {
            id: id(3),
            desc: md::ComputePipelineDesc { function: id(2) },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginCompute,
                md::Command::SetComputePipelineState(Some(id(3))),
                md::Command::DispatchThreadgroups {
                    groups: [1, 1, 1],
                    threads_per_threadgroup: [4, 1, 1],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    file::write(path, &records).unwrap();
}

fn decode_metallib(data: &[u8]) -> lampas_shader::metallib::air::ir::Module {
    let library = Library::parse(data).unwrap();
    let bitcode = library.functions[0].bitcode.as_ref().unwrap();
    lampas_shader::metallib::air::decode(bitcode).unwrap()
}

#[test]
fn metallib_trace_and_instrumentation_plans_instrument_air() {
    let dir = TempDir::new("plan");
    let path = dir.path().join("metallib.lcap");
    write_capture(&path);
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();

    let trace_plan = trace::plan(&capture, 1, 3, Invocation::Compute { x: 1, y: 0, z: 0 }, 4)
        .expect("trace plan");
    assert_eq!(trace_plan.buffer_index, 1);
    assert!(!trace_plan.points.is_empty());
    let InstrumentedShader::Metallib(data) = &trace_plan.instrumented else {
        panic!("expected metallib instrumented shader");
    };
    let module = decode_metallib(data);
    let interface = lampas_shader::metallib::air::interface::parse(&module);
    let entry = interface.by_name("main").expect("entry");
    assert_eq!(entry.arguments.len(), 3);
    assert_eq!(entry.arguments[2].location_index, Some(1));

    let instrumentation_plan =
        instrumentation::plan(&capture, 1, 3, TraceStage::Compute).expect("instrumentation plan");
    assert_eq!(instrumentation_plan.buffer_index, 1);
    assert_eq!(instrumentation_plan.layout.blocks.len(), 1);
    let InstrumentedShader::Metallib(data) = &instrumentation_plan.instrumented else {
        panic!("expected metallib instrumented shader");
    };
    let module = decode_metallib(data);
    assert!(
        module
            .globals
            .iter()
            .any(|global| global.name == "air.atomic.global.add.u.i32" && global.is_proto)
    );
}
