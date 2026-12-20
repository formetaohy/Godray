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
            "lampas-query-pipeline-usage-{name}-{}-{sequence}",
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

fn buffer(id_value: ObjectId, name: &str, size: u64) -> md::Record {
    md::Record::Resource {
        id: id_value,
        created: 1,
        resource: md::ResourceDesc {
            name: name.to_owned(),
            heap: md::HeapType::Default,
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

fn queue() -> md::Record {
    md::Record::Queue {
        id: id(20),
        queue: md::QueueDesc {
            queue_type: 0,
            priority: 0,
            flags: 0,
            node_mask: 0,
        },
        timestamp_frequency: 1,
    }
}

fn frame(commands: Vec<md::Command>) -> Vec<md::Record> {
    vec![
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands,
            },
        },
        md::Record::FrameEnd(1),
    ]
}

fn header() -> Vec<md::Record> {
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
    ]
}

fn uav_root_signature() -> Vec<u8> {
    let words: &[u32] = &[
        2, 1, 24, 0, 0, 0, // header
        0, 0, 36, // descriptor table root parameter 0
        1, 44, // payload: one range at byte 44
        1, 1, 0, 0, 0, 0, // UAV range register 0 space 0 count 1
    ];
    let mut blob = Vec::new();
    for word in words {
        blob.extend_from_slice(&word.to_le_bytes());
    }
    blob
}

#[test]
fn normal_compute_pipeline_uav_binding_tracks_read_write_usage() {
    let scratch = Scratch::new("uav");
    let shader = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/fixtures/dxil_uav_probe.dxil"
    ))
    .expect("DXIL UAV probe fixture");
    let root = id(4);
    let pipeline = id(7);
    let heap = id(8);
    let mut records = header();
    records.push(buffer(id(1), "output", 64));
    records.push(md::Record::RootSignature {
        id: root,
        root_signature: md::RootSignature {
            node_mask: 0,
            blob: uav_root_signature(),
            library: None,
        },
    });
    records.push(md::Record::Pipeline {
        id: pipeline,
        pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
            root_signature: Some(root),
            cs: shader,
            node_mask: 0,
            cached_pso: Vec::new(),
            flags: 0,
        })),
    });
    records.push(md::Record::DescriptorHeap {
        id: heap,
        heap: md::DescriptorHeapDesc {
            heap_type: 2,
            num_descriptors: 1,
            flags: 0,
            node_mask: 0,
            gpu_start: 0,
            increment: 0,
        },
    });
    records.push(md::Record::Descriptor {
        frame: 1,
        heap,
        index: 0,
        descriptor: md::Descriptor::UnorderedAccessView {
            resource: Some(id(1)),
            counter_resource: None,
            desc: None,
        },
    });
    records.push(queue());
    records.extend(frame(vec![
        md::Command::SetDescriptorHeaps { heaps: vec![heap] },
        md::Command::SetComputeRootSignature {
            root_signature: Some(root),
        },
        md::Command::SetComputeRootDescriptorTable {
            root_parameter: 0,
            base: md::DescriptorRef { heap, index: 0 },
        },
        md::Command::SetPipelineState {
            pipeline: Some(pipeline),
        },
        md::Command::Dispatch { x: 1, y: 1, z: 1 },
    ]));
    let path = scratch.dir.join("uav.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let query = lampas_query::adapter::direct3d::query_frame(&capture, 1);
    let dispatch = query.events.last().expect("dispatch event");
    assert!(dispatch.accesses.iter().any(|access| {
        access.resource == id(1) && access.access == lampas_query::Access::Write
    }));
    let usage = lampas_query::adapter::direct3d::usage_text(&capture, 1, id(1)).unwrap();
    assert!(usage.contains("5 write dispatch 1 1 1"), "{usage}");
    let draw = lampas_query::adapter::direct3d::draw_text(&capture, 1, 5).unwrap();
    assert!(
        draw.contains("binding stage=cs kind=uav set=0 binding=0 resource=1 offset=0 name=output"),
        "{draw}"
    );
}

fn two_uav_root_signature() -> Vec<u8> {
    let words: &[u32] = &[
        2, 1, 24, 0, 0, 0, // header
        0, 0, 36, // descriptor table root parameter 0
        1, 44, // payload: one range at byte 44
        1, 2, 0, 0, 0, 0, // UAV range register 0 space 0 count 2
    ];
    let mut blob = Vec::new();
    for word in words {
        blob.extend_from_slice(&word.to_le_bytes());
    }
    blob
}

#[test]
fn direct3d12_shader_access_prunes_unused_and_distinguishes_read_write_uavs() {
    let scratch = Scratch::new("uav-access");
    let shader = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/fixtures/readonly_uav_cs68.dxil"
    ))
    .expect("DXIL read/write UAV fixture");
    let root = id(4);
    let pipeline = id(7);
    let heap = id(8);
    let mut records = header();
    records.push(buffer(id(1), "input", 64));
    records.push(buffer(id(2), "output", 64));
    records.push(md::Record::RootSignature {
        id: root,
        root_signature: md::RootSignature {
            node_mask: 0,
            blob: two_uav_root_signature(),
            library: None,
        },
    });
    records.push(md::Record::Pipeline {
        id: pipeline,
        pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
            root_signature: Some(root),
            cs: shader,
            node_mask: 0,
            cached_pso: Vec::new(),
            flags: 0,
        })),
    });
    records.push(md::Record::DescriptorHeap {
        id: heap,
        heap: md::DescriptorHeapDesc {
            heap_type: 2,
            num_descriptors: 2,
            flags: 0,
            node_mask: 0,
            gpu_start: 0,
            increment: 0,
        },
    });
    for (index, resource) in [(0u32, id(1)), (1u32, id(2))] {
        records.push(md::Record::Descriptor {
            frame: 1,
            heap,
            index,
            descriptor: md::Descriptor::UnorderedAccessView {
                resource: Some(resource),
                counter_resource: None,
                desc: None,
            },
        });
    }
    records.push(queue());
    records.extend(frame(vec![
        md::Command::SetDescriptorHeaps { heaps: vec![heap] },
        md::Command::SetComputeRootSignature {
            root_signature: Some(root),
        },
        md::Command::SetComputeRootDescriptorTable {
            root_parameter: 0,
            base: md::DescriptorRef { heap, index: 0 },
        },
        md::Command::SetPipelineState {
            pipeline: Some(pipeline),
        },
        md::Command::Dispatch { x: 1, y: 1, z: 1 },
    ]));
    let path = scratch.dir.join("uav-access.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let query = lampas_query::adapter::direct3d::query_frame(&capture, 1);
    let dispatch = query.events.last().expect("dispatch event");
    assert!(
        dispatch.accesses.iter().any(|access| {
            access.resource == id(1) && access.access == lampas_query::Access::Read
        })
    );
    assert!(dispatch.accesses.iter().any(|access| {
        access.resource == id(2) && access.access == lampas_query::Access::Write
    }));
    let input_draw = lampas_query::adapter::direct3d::draw_text(&capture, 1, 5).unwrap();
    assert!(
        input_draw
            .contains("binding stage=cs kind=uav set=0 binding=0 resource=1 offset=0 name=input"),
        "{input_draw}"
    );
    assert!(input_draw.contains("access=read"), "{input_draw}");
    let output_draw = lampas_query::adapter::direct3d::usage_text(&capture, 1, id(2)).unwrap();
    assert!(
        output_draw.contains("5 write dispatch 1 1 1"),
        "{output_draw}"
    );
}

#[test]
fn execute_indirect_tracks_vertex_index_and_unordered_access_arguments() {
    let scratch = Scratch::new("indirect");
    let mut arguments = Vec::new();
    arguments.extend_from_slice(&0x1000u64.to_le_bytes());
    arguments.extend_from_slice(&64u32.to_le_bytes());
    arguments.extend_from_slice(&16u32.to_le_bytes());
    arguments.extend_from_slice(&0x2000u64.to_le_bytes());
    arguments.extend_from_slice(&64u32.to_le_bytes());
    arguments.extend_from_slice(&57u32.to_le_bytes());
    arguments.extend_from_slice(&0x3000u64.to_le_bytes());
    for word in [3u32, 1, 0, 0, 0] {
        arguments.extend_from_slice(&word.to_le_bytes());
    }
    assert_eq!(arguments.len(), 60);
    let mut records = header();
    records.push(buffer(id(1), "vertices", 64));
    records.push(buffer(id(2), "indices", 64));
    records.push(buffer(id(3), "output", 64));
    records.push(buffer(id(4), "arguments", arguments.len() as u64));
    for (resource, address) in [(id(1), 0x1000u64), (id(2), 0x2000), (id(3), 0x3000)] {
        records.push(md::Record::BufferAddress { resource, address });
    }
    records.push(md::Record::CommandSignature {
        id: id(9),
        signature: md::CommandSignature {
            root_signature: None,
            byte_stride: 60,
            node_mask: 0,
            arguments: vec![
                md::IndirectArgument::VertexBuffer { slot: 0 },
                md::IndirectArgument::IndexBuffer,
                md::IndirectArgument::UnorderedAccessView { root_parameter: 0 },
                md::IndirectArgument::DrawIndexed,
            ],
        },
    });
    records.push(queue());
    records.extend(frame(vec![md::Command::ExecuteIndirect {
        command_signature: id(9),
        max_command_count: 1,
        argument_buffer: id(4),
        argument_buffer_offset: 0,
        count_buffer: None,
        count_buffer_offset: 0,
    }]));
    records.push(md::Record::Content {
        frame: 1,
        stage: ContentStage::Start,
        resource: id(4),
        data: arguments,
    });
    let path = scratch.dir.join("indirect.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let query = lampas_query::adapter::direct3d::query_frame(&capture, 1);
    let event = query.events.first().expect("execute indirect event");
    let access = |resource| {
        event
            .accesses
            .iter()
            .find(|access| access.resource == resource)
            .map(|access| access.access)
    };
    assert_eq!(access(id(4)), Some(lampas_query::Access::Read));
    assert_eq!(access(id(1)), Some(lampas_query::Access::Read));
    assert_eq!(access(id(2)), Some(lampas_query::Access::Read));
    assert_eq!(access(id(3)), Some(lampas_query::Access::ReadWrite));
}

#[test]
fn pipelines_report_state_objects_alongside_stream_pipelines() {
    let scratch = Scratch::new("pipelines");
    let mut records = header();
    records.push(md::Record::StateObject {
        id: id(6),
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 3,
                roots: vec![0],
                subobjects: vec![
                    md::StateSubobject::DxilLibrary {
                        library: b"dxil".to_vec(),
                        exports: vec![md::ShaderExport {
                            name: "RayGen".to_owned(),
                            rename: None,
                            flags: 0,
                        }],
                    },
                    md::StateSubobject::HitGroup {
                        export_name: "HitGroup".to_owned(),
                        kind: 0,
                        any_hit: None,
                        closest_hit: Some("ClosestHit".to_owned()),
                        intersection: None,
                    },
                    md::StateSubobject::WorkGraph {
                        program_name: "Graph".to_owned(),
                        flags: 0,
                        entrypoints: Vec::new(),
                        nodes: Vec::new(),
                    },
                ],
            },
        },
    });
    let path = scratch.dir.join("pipelines.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let text = lampas_query::adapter::direct3d::pipelines_text(&capture);
    assert!(text.contains("6 state-object type=raytracing"), "{text}");
    assert!(text.contains("subobjects=3"), "{text}");
    assert!(text.contains("libraries=1 exports=1"), "{text}");
    assert!(text.contains("hitGroups=1 workGraphs=1"), "{text}");
}

#[test]
fn byte_offset_views_propagate_ranges_to_usage_and_dynamic_events() {
    let scratch = Scratch::new("byte-offset");
    let shader = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/fixtures/readonly_uav_cs68.dxil"
    ))
    .expect("DXIL read/write UAV fixture");
    let root = id(4);
    let pipeline = id(7);
    let heap = id(8);
    let mut records = header();
    records.push(md::Record::ByteOffsetViewsSupport(
        md::ByteOffsetViewsSupport { supported: true },
    ));
    records.push(buffer(id(1), "input", 64));
    records.push(buffer(id(2), "output", 64));
    records.push(md::Record::RootSignature {
        id: root,
        root_signature: md::RootSignature {
            node_mask: 0,
            blob: two_uav_root_signature(),
            library: None,
        },
    });
    records.push(md::Record::Pipeline {
        id: pipeline,
        pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
            root_signature: Some(root),
            cs: shader,
            node_mask: 0,
            cached_pso: Vec::new(),
            flags: 0,
        })),
    });
    records.push(md::Record::DescriptorHeap {
        id: heap,
        heap: md::DescriptorHeapDesc {
            heap_type: 2,
            num_descriptors: 2,
            flags: 0,
            node_mask: 0,
            gpu_start: 0,
            increment: 0,
        },
    });
    for (index, resource, offset) in [(0u32, id(1), 16u64), (1, id(2), 32)] {
        records.push(md::Record::Descriptor {
            frame: 1,
            heap,
            index,
            descriptor: md::Descriptor::UnorderedAccessView {
                resource: Some(resource),
                counter_resource: None,
                desc: Some(md::UavDesc {
                    format: 41,
                    dimension: md::UavDimension::BufferByteOffset {
                        offset,
                        size: 16,
                        structure_byte_stride: 0,
                        counter_offset: 0,
                        flags: 0,
                    },
                }),
            },
        });
    }
    records.push(queue());
    records.extend(frame(vec![
        md::Command::SetDescriptorHeaps { heaps: vec![heap] },
        md::Command::SetComputeRootSignature {
            root_signature: Some(root),
        },
        md::Command::SetComputeRootDescriptorTable {
            root_parameter: 0,
            base: md::DescriptorRef { heap, index: 0 },
        },
        md::Command::SetPipelineState {
            pipeline: Some(pipeline),
        },
        md::Command::Dispatch { x: 1, y: 1, z: 1 },
        md::Command::SetComputeRootDescriptorTable {
            root_parameter: 0,
            base: md::DescriptorRef { heap, index: 1 },
        },
        md::Command::Dispatch { x: 1, y: 1, z: 1 },
    ]));
    let path = scratch.dir.join("byte-offset.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let query = lampas_query::adapter::direct3d::query_frame(&capture, 1);
    let dispatch = query
        .events
        .iter()
        .find(|event| event.id == 5)
        .expect("first dispatch event");
    let range = |resource| {
        dispatch
            .dynamic_access(resource)
            .map(|access| access.ranges.clone())
    };
    let input = range(id(1)).expect("input dynamic ranges");
    assert_eq!(input.len(), 1);
    assert_eq!(input[0].offset, 16);
    assert_eq!(input[0].size, 16);
    let output = range(id(2)).expect("output dynamic ranges");
    assert_eq!(output.len(), 1);
    assert_eq!(output[0].offset, 32);
    assert_eq!(output[0].size, 16);
    let input_usage = lampas_query::adapter::direct3d::usage_text(&capture, 1, id(1)).unwrap();
    assert!(input_usage.contains("ranges=16+16:"), "{input_usage}");
    let output_usage = lampas_query::adapter::direct3d::usage_text(&capture, 1, id(2)).unwrap();
    assert!(output_usage.contains("ranges=32+16:"), "{output_usage}");
    let flow = lampas_query::flow(&query, 7, 2).unwrap();
    assert_eq!(flow.event, 7);
    let edge = flow
        .upstream
        .iter()
        .find(|edge| edge.from == dispatch.id && edge.resource == id(2))
        .expect("flow edge from first dispatch to second dispatch");
    assert_eq!(edge.ranges.len(), 1);
    assert_eq!(edge.ranges[0].offset, 32);
    assert_eq!(edge.ranges[0].size, 16);
}
