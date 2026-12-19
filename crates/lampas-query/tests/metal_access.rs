use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_metal::file;
use lampas_model::metal as md;
use lampas_query::BindingAccess;
use lampas_shader::access::{Binding, BindingAccess as ShaderBindingAccess, BindingClass};
use lampas_shader::access_trace::{DynamicAccess, StageAccess};
use lampas_shader::reflect::ShaderStage;

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

const SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(
    constant float4& params [[buffer(0)]],
    device float* out [[buffer(1)]],
    uint gid [[thread_position_in_grid]])
{
    out[gid] = params.x;
}
"#;

fn write_capture(path: &std::path::Path) {
    let buffer = |length: u64| md::ResourceKind::Buffer(md::BufferDesc { length, options: 0 });
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Resource {
            id: id(10),
            created: 1,
            resource: md::ResourceDesc {
                name: "params".to_owned(),
                kind: buffer(64),
            },
        },
        md::Record::Resource {
            id: id(11),
            created: 1,
            resource: md::ResourceDesc {
                name: "out".to_owned(),
                kind: buffer(64),
            },
        },
        md::Record::Library {
            id: id(1),
            library: md::Library {
                source: true,
                data: SOURCE.as_bytes().to_vec(),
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
                name: "shade".to_owned(),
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
                md::Command::SetComputeBuffer {
                    index: 0,
                    resource: Some(id(10)),
                    offset: 0,
                },
                md::Command::SetComputeBuffer {
                    index: 1,
                    resource: Some(id(11)),
                    offset: 0,
                },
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

fn trace() -> DynamicAccess {
    DynamicAccess {
        stages: vec![StageAccess {
            stage: ShaderStage::Compute,
            bindings: vec![lampas_shader::access_trace::BindingElementAccess {
                binding: Binding::new(BindingClass::Buffer, 0, 0),
                element: 0,
                access: ShaderBindingAccess::from_bools(true, false),
            }],
            heaps: Vec::new(),
            addresses: Vec::new(),
            unresolved: false,
            truncated: false,
        }],
        total: 1,
        truncated: false,
    }
}

#[test]
fn metal_dynamic_access_converges_frame_usage_and_constants() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metal-access-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    write_capture(&path);
    let capture = file::Capture::load(&path, lampas_format::Verification::Complete).unwrap();

    let static_frame = lampas_query::adapter::metal::query_frame(&capture, 1);
    let static_event = static_frame
        .events
        .iter()
        .find(|event| event.id == 5)
        .unwrap();
    assert!(
        static_event
            .accesses
            .iter()
            .any(|access| access.resource == id(11) && access.access.is_write())
    );

    let mut traces = BTreeMap::new();
    traces.insert(5, trace());
    let frame = lampas_query::adapter::metal::query_frame_with_access(&capture, 1, &traces);
    let event = frame.events.iter().find(|event| event.id == 5).unwrap();
    assert!(
        event
            .accesses
            .iter()
            .any(|access| access.resource == id(10) && access.access.name() == "read")
    );
    assert!(
        !event
            .accesses
            .iter()
            .any(|access| access.resource == id(11)),
        "dynamic complete stage should replace conservative static edges"
    );
    let detail = event.dynamic_access(id(10)).expect("dynamic detail");
    assert_eq!(detail.access.name(), "read");
    assert_eq!(detail.elements.len(), 1);
    assert_eq!(detail.elements[0].stage, "compute");
    assert_eq!(detail.elements[0].binding, 0);
    assert_eq!(detail.elements[0].element, 0);

    let constants = lampas_query::adapter::metal::constants_report_with_dynamic(
        &capture,
        1,
        5,
        None,
        Some(&trace()),
    )
    .unwrap();
    let params = constants
        .bindings
        .iter()
        .find(|binding| binding.name == "params")
        .unwrap();
    assert_eq!(params.access, Some(BindingAccess::from_role(true, false)));
    assert_eq!(constants.elements.len(), 1);
    assert_eq!(constants.elements[0].stage, "compute");
    assert_eq!(constants.elements[0].binding, 0);
    assert_eq!(constants.elements[0].element, 0);
    let _ = std::fs::remove_dir_all(directory);
}
