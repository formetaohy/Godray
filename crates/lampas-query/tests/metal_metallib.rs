use lampas_core::ObjectId;
use lampas_format::Verification;
use lampas_metal::file;
use lampas_model::ContentStage;
use lampas_model::metal as md;
use lampas_shader::metallib::fixture::{FixtureFunction, kernel_reflection, library};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn params_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 112];
    bytes[0..4].copy_from_slice(&1.5f32.to_le_bytes());
    for (index, value) in [2.0f32, 3.0, 4.0].into_iter().enumerate() {
        let offset = 16 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (index, value) in [5.0f32, 9.0, 13.0].into_iter().enumerate() {
        let offset = 32 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn write_capture(path: &std::path::Path) {
    let metallib = library(&[FixtureFunction {
        name: "process".to_owned(),
        program: 2,
        reflection: Some(kernel_reflection()),
    }]);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "params".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 112,
                    options: 0,
                }),
            },
        },
        md::Record::Library {
            id: id(2),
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
            id: id(3),
            function: md::Function {
                library: id(2),
                name: "process".to_owned(),
            },
        },
        md::Record::ComputePipeline {
            id: id(4),
            desc: md::ComputePipelineDesc { function: id(3) },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetComputePipelineState(Some(id(4))),
                md::Command::SetComputeBuffer {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
                },
                md::Command::DispatchThreadgroups {
                    groups: [1, 1, 1],
                    threads_per_threadgroup: [8, 8, 1],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: params_bytes(),
        },
    ];
    file::write(path, &records).unwrap();
}

#[test]
fn metallib_reflection_and_constants_decode_offline_layouts() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metallib-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    write_capture(&path);
    let capture = file::Capture::load(&path, Verification::Complete).unwrap();

    let reflection = lampas_query::adapter::metal::reflection_text(&capture, None);
    assert!(reflection.starts_with("shaders 1\n"), "{reflection}");
    assert!(
        reflection.contains("shader function:3 stage=compute\n"),
        "{reflection}"
    );
    assert!(
        reflection.contains(
            "binding function:3 kind=\"uniform buffer\" set=0 binding=0 array=scalar name=params size=112\n"
        ),
        "{reflection}"
    );
    assert!(
        reflection
            .contains("layout function:3 binding=0:0 path=factor offset=0 size=4 type=float\n"),
        "{reflection}"
    );
    assert!(
        reflection
            .contains("layout function:3 binding=0:0 path=color offset=16 size=16 type=floatx3\n"),
        "{reflection}"
    );
    assert!(
        reflection.contains(
            "layout function:3 binding=0:0 path=values offset=32 size=12 type=float[3] stride=4\n"
        ),
        "{reflection}"
    );
    assert!(
        reflection.contains(
            "layout function:3 binding=0:0 path=transform offset=48 size=64 type=floatx4x4 stride=16 rowMajor=0\n"
        ),
        "{reflection}"
    );
    assert!(
        reflection.contains(
            "binding function:3 kind=\"storage buffer\" set=0 binding=1 array=scalar name=output size=4\n"
        ),
        "{reflection}"
    );
    assert!(
        reflection.contains("layout function:3 binding=0:1 path=- offset=0 size=4 type=float\n"),
        "{reflection}"
    );
    assert!(
        reflection.contains("binding function:3 kind=\"sampled image\" set=0 binding=3 array=scalar name=input_tex\n"),
        "{reflection}"
    );
    assert!(
        reflection
            .contains("binding function:3 kind=sampler set=0 binding=0 array=scalar name=smp\n"),
        "{reflection}"
    );

    let constants = lampas_query::adapter::metal::constants_text(&capture, 1, 3, None).unwrap();
    assert!(
        constants.starts_with("event 3 frame 1 constants 1\n"),
        "{constants}"
    );
    assert!(
        constants.contains(
            "constant stage=compute kind=constantBuffer name=params offset=0 size=112 binding=0 resource=1\n"
        ),
        "{constants}"
    );
    assert!(
        constants.contains(
            "value stage=compute kind=constantBuffer path=factor offset=0 type=float value=1.5\n"
        ),
        "{constants}"
    );
    assert!(
        constants.contains(
            "value stage=compute kind=constantBuffer path=color offset=16 type=floatx3 value=(2.0,3.0,4.0)\n"
        ),
        "{constants}"
    );
    assert!(
        constants.contains(
            "value stage=compute kind=constantBuffer path=values offset=32 type=float[3] value=[5.0,9.0,13.0]\n"
        ),
        "{constants}"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn metallib_without_reflection_reports_an_issue() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metallib-bare-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    let metallib = library(&[FixtureFunction {
        name: "process".to_owned(),
        program: 2,
        reflection: None,
    }]);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Library {
            id: id(2),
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
            id: id(3),
            function: md::Function {
                library: id(2),
                name: "process".to_owned(),
            },
        },
        md::Record::ComputePipeline {
            id: id(4),
            desc: md::ComputePipelineDesc { function: id(3) },
        },
    ];
    file::write(&path, &records).unwrap();
    let capture = file::Capture::load(&path, Verification::Complete).unwrap();
    let reflection = lampas_query::adapter::metal::reflection_text(&capture, None);
    assert!(
        reflection.contains("carries no reflection data"),
        "{reflection}"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn metadata_only_library_reports_reflection_and_constants_issues() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metallib-metadata-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    write_capture(&path);
    let mut capture = file::Capture::load(&path, Verification::Complete).unwrap();
    let library = capture.libraries.get_mut(&id(2)).unwrap();
    library.source = false;
    library.data.clear();
    assert!(library.metadata_only());
    let reflection = lampas_query::adapter::metal::reflection_text(&capture, None);
    assert!(
        reflection.contains("no embedded source or metallib"),
        "{reflection}"
    );
    let constants = lampas_query::adapter::metal::constants_text(&capture, 1, 3, None).unwrap();
    assert!(
        constants.contains("no embedded source or metallib"),
        "{constants}"
    );
    let _ = std::fs::remove_dir_all(&directory);
}
