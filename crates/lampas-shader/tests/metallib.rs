use lampas_shader::metallib::container::{Library, ProgramType};
use lampas_shader::metallib::fixture::{FixtureFunction, kernel_reflection, library};
use lampas_shader::{BindingKind, LayoutType, ScalarKind, ScalarType};

fn build_kernel_reflection() -> Vec<u8> {
    kernel_reflection()
}

fn fixture_library() -> Vec<u8> {
    library(&[FixtureFunction {
        name: "process".to_owned(),
        program: 2,
        reflection: Some(build_kernel_reflection()),
    }])
}

#[test]
fn container_header_and_function_list_are_parsed() {
    let data = fixture_library();
    let library = Library::parse(&data).unwrap();
    assert_eq!(library.header.major, 1);
    assert_eq!(library.header.minor, 2);
    assert_eq!(library.header.patch, 7);
    assert_eq!(library.functions.len(), 1);
    assert_eq!(library.functions[0].name, "process");
    assert_eq!(library.functions[0].program, ProgramType::Compute);
    assert!(library.functions[0].reflection_data.is_some());
}

#[test]
fn kernel_reflection_decodes_bindings_and_layout() {
    let data = fixture_library();
    let reflection = lampas_shader::metallib::reflection(&data, "process")
        .unwrap()
        .expect("kernel reflection is present");
    assert_eq!(reflection.stage, lampas_shader::ShaderStage::Compute);

    let params = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "params")
        .expect("params binding exists");
    assert_eq!(params.kind, BindingKind::UniformBuffer);
    assert_eq!(params.register, 0);

    let output = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "output")
        .expect("output binding exists");
    assert_eq!(output.kind, BindingKind::StorageBuffer { read_only: false });
    assert_eq!(output.register, 1);

    let texture = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "input_tex")
        .expect("texture binding exists");
    assert_eq!(
        texture.kind,
        BindingKind::SampledImage {
            depth: false,
            arrayed: false,
            multisampled: false,
            combined: false,
        }
    );
    assert_eq!(texture.register, 3);

    let sampler = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "smp")
        .expect("sampler binding exists");
    assert_eq!(sampler.kind, BindingKind::Sampler { comparison: false });

    assert_eq!(reflection.constant_buffers.len(), 1);
    let buffer = &reflection.constant_buffers[0];
    assert_eq!(buffer.name, "params");
    assert_eq!(buffer.register, 0);
    let members = buffer.layout.members();
    assert_eq!(members.len(), 4);
    assert_eq!(members[0].name, "factor");
    assert_eq!(members[0].offset, 0);
    assert_eq!(
        members[0].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        })
    );
    assert_eq!(members[1].name, "color");
    assert_eq!(members[1].offset, 16);
    assert_eq!(
        members[1].ty,
        LayoutType::Padded {
            inner: Box::new(LayoutType::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::Float,
                    width: 32,
                },
                count: 3,
            }),
            size: 16,
            align: 16,
        }
    );
    assert_eq!(members[2].name, "values");
    assert_eq!(members[2].offset, 32);
    assert_eq!(
        members[2].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            })),
            length: Some(3),
            stride: 4,
        }
    );
    assert_eq!(members[3].name, "transform");
    assert_eq!(members[3].offset, 48);
    assert_eq!(
        members[3].ty,
        LayoutType::Matrix {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            rows: 4,
            columns: 4,
            stride: 16,
            row_major: false,
        }
    );
    assert_eq!(buffer.layout.size(), 112);
}

#[test]
fn library_without_reflection_reports_no_data() {
    let data = library(&[FixtureFunction {
        name: "bare".to_owned(),
        program: 2,
        reflection: None,
    }]);
    let library = Library::parse(&data).unwrap();
    assert_eq!(library.functions.len(), 1);
    assert!(library.functions[0].reflection_data.is_none());
    let error = lampas_shader::metallib::reflection(&data, "bare").unwrap_err();
    assert!(
        error.to_string().contains("carries no reflection data"),
        "{error}"
    );
}

#[test]
fn missing_function_reports_an_error() {
    let data = fixture_library();
    let error = lampas_shader::metallib::reflection(&data, "absent").unwrap_err();
    assert!(error.to_string().contains("no function absent"), "{error}");
}

#[test]
fn truncated_and_foreign_input_is_rejected() {
    let data = fixture_library();
    assert!(Library::parse(&data[..40]).is_err());
    assert!(Library::parse(&data[..data.len() - 5]).is_err());
    let mut corrupted = data.clone();
    corrupted[0] = b'X';
    assert!(Library::parse(&corrupted).is_err());
    assert!(Library::parse(&[]).is_err());
}

#[test]
fn truncated_reflection_flatbuffer_is_rejected() {
    let airr = build_kernel_reflection();
    let half = airr.len() / 2;
    let data = library(&[FixtureFunction {
        name: "process".to_owned(),
        program: 2,
        reflection: Some(airr[..half].to_vec()),
    }]);
    assert!(lampas_shader::metallib::reflection(&data, "process").is_err());
}

#[test]
fn library_with_multiple_functions_resolves_each_entry() {
    let data = library(&[
        FixtureFunction {
            name: "process".to_owned(),
            program: 2,
            reflection: Some(build_kernel_reflection()),
        },
        FixtureFunction {
            name: "second".to_owned(),
            program: 0,
            reflection: None,
        },
    ]);
    let library = Library::parse(&data).unwrap();
    assert_eq!(library.functions.len(), 2);
    assert_eq!(library.functions[0].program, ProgramType::Compute);
    assert_eq!(library.functions[1].program, ProgramType::Vertex);
    assert!(library.functions[0].reflection_data.is_some());
    assert!(library.functions[1].reflection_data.is_none());
    let reflection = lampas_shader::metallib::reflection(&data, "process")
        .unwrap()
        .expect("kernel reflection is present");
    assert_eq!(reflection.stage, lampas_shader::ShaderStage::Compute);
}
