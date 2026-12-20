use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file::{Capture, Error, frame_resources, summary, validate_text, write};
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
            "lampas-direct3d-file-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.lcap"))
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

fn buffer_resource(name: &str, size: u64, heap: md::HeapType) -> md::ResourceDesc {
    md::ResourceDesc {
        name: name.to_owned(),
        heap,
        heap_flags: 0,
        alignment: 0,
        flags: 0,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Buffer { size },
        placement: md::ResourcePlacement::Committed,
    }
}

fn sample_records() -> Vec<md::Record> {
    vec![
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
        md::Record::Runtime(md::RuntimeInfo {
            sdk_version: 621,
            library_path: "D3D12\\D3D12Core.dll".to_owned(),
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: buffer_resource("upload", 64, md::HeapType::Upload),
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: buffer_resource("output", 64, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "color".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 1,
                initial_state: 4,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    dimension: md::TextureDimension::Texture2D,
                    width: 4,
                    height: 4,
                    depth_or_array_size: 1,
                    mip_levels: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: 0,
                    layout_guid: None,
                    sampler_feedback_mip_region: [0, 0, 0],
                }),
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::RootSignature {
            id: id(8),
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
                library: None,
            },
        },
        md::Record::DescriptorHeap {
            id: id(9),
            heap: md::DescriptorHeapDesc {
                heap_type: 2,
                num_descriptors: 4,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md::Record::Descriptor {
            frame: 1,
            heap: id(9),
            index: 0,
            descriptor: md::Descriptor::RenderTargetView {
                resource: Some(id(3)),
                desc: None,
            },
        },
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
                    md::Command::Barrier(md::ResourceBarrier::Transition {
                        resource: id(2),
                        subresource: 0,
                        before: 0,
                        after: 8,
                        flags: 0,
                    }),
                    md::Command::CopyBufferRegion {
                        destination: id(2),
                        destination_offset: 0,
                        source: id(1),
                        source_offset: 0,
                        size: 64,
                    },
                    md::Command::SetGraphicsRootSignature {
                        root_signature: Some(id(8)),
                    },
                    md::Command::OMSetRenderTargets {
                        render_targets: vec![md::DescriptorRef {
                            heap: id(9),
                            index: 0,
                        }],
                        depth_stencil: None,
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![7; 64],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![8; 64],
        },
        md::Record::Warning("note".to_owned()),
    ]
}

fn load_records(dir: &Path, name: &str, records: &[md::Record]) -> Result<Capture, Error> {
    let path = dir.join(format!("{name}.lcap"));
    let mut prepared = vec![md::Record::CaptureEnvironment(
        lampas_core::CaptureEnvironment::current(),
    )];
    prepared.extend_from_slice(records);
    write(&path, &prepared)?;
    Capture::load(&path, Verification::Complete)
}

fn rdat_library_with_root_signature(name: &str, blob: &[u8]) -> Vec<u8> {
    let mut strings = name.as_bytes().to_vec();
    strings.push(0);
    let mut subobject = Vec::new();
    subobject.extend_from_slice(&1u32.to_le_bytes());
    subobject.extend_from_slice(&0u32.to_le_bytes());
    subobject.extend_from_slice(&0u32.to_le_bytes());
    subobject.extend_from_slice(&(blob.len() as u32).to_le_bytes());
    let mut subobjects = Vec::new();
    subobjects.extend_from_slice(&1u32.to_le_bytes());
    subobjects.extend_from_slice(&(subobject.len() as u32).to_le_bytes());
    subobjects.extend_from_slice(&subobject);
    let parts: [(u32, Vec<u8>); 3] = [(1, strings), (5, blob.to_vec()), (6, subobjects)];
    let mut rdat = Vec::new();
    rdat.extend_from_slice(&0x10u32.to_le_bytes());
    rdat.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    let table = rdat.len();
    rdat.resize(table + parts.len() * 4, 0);
    for (index, (kind, body)) in parts.iter().enumerate() {
        let offset = rdat.len() as u32;
        rdat[table + index * 4..table + index * 4 + 4].copy_from_slice(&offset.to_le_bytes());
        rdat.extend_from_slice(&kind.to_le_bytes());
        rdat.extend_from_slice(&(body.len() as u32).to_le_bytes());
        rdat.extend_from_slice(body);
    }
    let mut container = vec![0u8; 36];
    container[..4].copy_from_slice(b"DXBC");
    container[28..32].copy_from_slice(&1u32.to_le_bytes());
    container[32..36].copy_from_slice(&36u32.to_le_bytes());
    container.extend_from_slice(b"RDAT");
    container.extend_from_slice(&(rdat.len() as u32).to_le_bytes());
    container.extend_from_slice(&rdat);
    container
}

#[test]
fn normalizes_root_signatures_created_from_library_subobjects() {
    let scratch = Scratch::new("root-library");
    let raw = vec![
        2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let library = rdat_library_with_root_signature("GlobalSig", &raw);
    let records = vec![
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
        md::Record::Runtime(md::RuntimeInfo {
            sdk_version: 621,
            library_path: "D3D12\\D3D12Core.dll".to_owned(),
        }),
        md::Record::RootSignature {
            id: id(8),
            root_signature: md::RootSignature {
                node_mask: 3,
                blob: Vec::new(),
                library: Some(md::RootSignatureLibrary {
                    blob: library,
                    subobject_name: "GlobalSig".to_owned(),
                }),
            },
        },
    ];
    let capture = load_records(&scratch.dir, "root-library", &records).unwrap();
    assert_eq!(capture.root_signatures[&id(8)].blob, raw);
    assert_eq!(capture.root_signatures[&id(8)].node_mask, 3);
}

#[test]
fn capture_file_round_trips_records_and_exposes_queries() {
    let scratch = Scratch::new("roundtrip");
    let capture = load_records(&scratch.dir, "capture", &sample_records()).unwrap();
    assert_eq!(capture.info.as_ref().unwrap().feature_level, 0xc000);
    assert_eq!(capture.info.as_ref().unwrap().executable, "probe.exe");
    assert_eq!(capture.device.as_ref().unwrap().name, "adapter");
    assert_eq!(capture.device.as_ref().unwrap().adapter_luid, 3);
    assert_eq!(
        capture.runtime,
        Some(md::RuntimeInfo {
            sdk_version: 621,
            library_path: "D3D12\\D3D12Core.dll".to_owned(),
        })
    );
    assert_eq!(capture.resources.len(), 3);
    let upload = capture.resource(id(1)).unwrap();
    assert_eq!(upload.name, "upload");
    assert_eq!(upload.resource.heap, md::HeapType::Upload);
    assert_eq!(upload.resource.buffer_size(), Some(64));
    assert!(capture.resource(id(3)).unwrap().resource.is_texture());
    assert_eq!(capture.root_signatures.len(), 1);
    assert_eq!(capture.descriptor_heaps.len(), 1);
    assert_eq!(capture.descriptors_for_frame(1).len(), 1);
    assert!(capture.descriptors_for_frame(2).is_empty());
    assert!(matches!(
        capture.resource(id(99)),
        Err(Error::MissingResource { resource: 99 })
    ));
    assert_eq!(capture.frames.len(), 1);
    assert_eq!(capture.frame_indices(), vec![1]);
    assert_eq!(capture.select_frame(Some(1)).unwrap(), 1);
    assert_eq!(capture.select_frame(None).unwrap(), 1);
    assert!(matches!(
        capture.select_frame(Some(9)),
        Err(Error::MissingFrame { frame: 9 })
    ));
    assert_eq!(
        capture.content(1, id(1), ContentStage::Start).unwrap(),
        &vec![7; 64][..]
    );
    assert_eq!(
        capture.content(1, id(2), ContentStage::End).unwrap(),
        &vec![8; 64][..]
    );
    assert!(capture.content(1, id(1), ContentStage::End).is_none());
    assert_eq!(capture.warnings, vec!["note".to_owned()]);
    assert!(capture.blockers.is_empty());
    assert_eq!(frame_resources(&capture, 1), vec![id(2)]);
    assert!(frame_resources(&capture, 2).is_empty());
    let submission = capture.check_replayable(1).unwrap();
    assert_eq!(submission.submissions.len(), 1);
    assert_eq!(submission.commands().count(), 4);
    assert_eq!(submission.submissions[0].queue(), id(20));
    assert!(matches!(
        capture.check_replayable(9),
        Err(Error::MissingFrame { frame: 9 })
    ));
    let summary = summary(&capture);
    for expected in [
        "graphics Direct3D 12",
        "runtimeSdkVersion 621",
        "resources 3",
        "rootSignatures 1",
        "pipelines 0",
        "descriptorHeaps 1",
        "frame 1 commands 4",
        "contentBytes 128",
    ] {
        assert!(summary.contains(expected), "{summary}");
    }
    let validated = validate_text(&capture);
    assert!(validated.contains("runtimeSdkVersion 621"), "{validated}");
    assert!(validated.contains("descriptors 1"), "{validated}");
    assert!(validated.contains("frames 1"), "{validated}");
}

#[test]
fn direct3d12_capture_overrides_start_content_and_checks_shape() {
    let scratch = Scratch::new("override");
    let mut capture = load_records(&scratch.dir, "override", &sample_records()).unwrap();
    capture
        .override_start_content(1, id(1), vec![5; 64])
        .unwrap();
    assert_eq!(
        capture.content(1, id(1), ContentStage::Start).unwrap(),
        &vec![5; 64][..]
    );
    let error = capture
        .override_start_content(1, id(1), vec![1; 63])
        .unwrap_err();
    assert!(error.to_string().contains("expected 64"), "{error}");
    let error = capture
        .override_start_content(1, id(99), vec![0; 64])
        .unwrap_err();
    assert!(matches!(error, Error::MissingResource { resource: 99 }));
    let error = capture
        .override_start_content(2, id(1), vec![0; 64])
        .unwrap_err();
    assert!(matches!(error, Error::MissingFrame { frame: 2 }));
}

#[test]
fn direct3d12_overrides_validate_and_replace_shaders_and_event_content() {
    use lampas_direct3d::file::ShaderTarget;
    let scratch = Scratch::new("shader-override");
    let mut records = sample_records();
    let dxbc = |fill: u8| {
        let mut bytes = vec![fill; 32];
        bytes[..4].copy_from_slice(b"DXBC");
        bytes
    };
    records.push(md::Record::Pipeline {
        id: id(30),
        pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
            root_signature: None,
            cs: dxbc(1),
            node_mask: 0,
            cached_pso: Vec::new(),
            flags: 0,
        })),
    });
    records.push(md::Record::StateObject {
        id: id(31),
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 3,
                roots: Vec::new(),
                subobjects: vec![md::StateSubobject::DxilLibrary {
                    library: dxbc(2),
                    exports: Vec::new(),
                }],
            },
        },
    });
    records.push(md::Record::Resource {
        id: id(4),
        created: 1,
        resource: buffer_resource("readback", 64, md::HeapType::Readback),
    });
    let msaa_desc = md::ResourceDesc {
        name: "msaa".to_owned(),
        heap: md::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags: 1,
        initial_state: 4,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Texture(md::TextureDesc {
            dimension: md::TextureDimension::Texture2D,
            width: 1,
            height: 1,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 28,
            sample_count: 2,
            sample_quality: 0,
            layout: 0,
            layout_guid: None,
            sampler_feedback_mip_region: [0, 0, 0],
        }),
        placement: md::ResourcePlacement::Committed,
    };
    let msaa_size = lampas_direct3d::layout::msaa_layout(&msaa_desc)
        .unwrap()
        .total_bytes as usize;
    records.push(md::Record::Resource {
        id: id(5),
        created: 1,
        resource: msaa_desc,
    });
    records.push(md::Record::Content {
        frame: 1,
        stage: ContentStage::End,
        resource: id(3),
        data: vec![0; 64],
    });
    let mut capture = load_records(&scratch.dir, "shader-override", &records).unwrap();

    let pipeline = "pipeline:30:cs".parse::<ShaderTarget>().unwrap();
    let error = capture.override_shader(pipeline, vec![0; 32]).unwrap_err();
    assert!(
        error.to_string().contains("not a DXBC container"),
        "{error}"
    );
    let error = capture.override_shader(pipeline, vec![0; 8]).unwrap_err();
    assert!(
        error.to_string().contains("at least a 32 byte DXBC"),
        "{error}"
    );
    let error = capture
        .override_shader("pipeline:30:vs".parse().unwrap(), dxbc(8))
        .unwrap_err();
    assert!(error.to_string().contains("has no vs shader"), "{error}");
    let error = capture
        .override_shader("pipeline:99:cs".parse().unwrap(), dxbc(8))
        .unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
    let replacement = dxbc(9);
    capture
        .override_shader(pipeline, replacement.clone())
        .unwrap();
    let md::PipelineDesc::Compute(compute) = &capture.pipelines[&id(30)] else {
        panic!("expected compute pipeline");
    };
    assert_eq!(compute.cs, replacement);
    let error = capture.override_shader(pipeline, dxbc(8)).unwrap_err();
    assert!(error.to_string().contains("more than once"), "{error}");
    let error = "pipeline:30:grid".parse::<ShaderTarget>().unwrap_err();
    assert!(error.contains("shader stage"), "{error}");

    let state_library = "state:31:library:0".parse::<ShaderTarget>().unwrap();
    let error = capture
        .override_shader("state:31:library:1".parse().unwrap(), dxbc(6))
        .unwrap_err();
    assert!(error.to_string().contains("1 DXIL libraries"), "{error}");
    let library = dxbc(7);
    capture
        .override_shader(state_library, library.clone())
        .unwrap();
    let md::StateSubobject::DxilLibrary {
        library: stored, ..
    } = &capture.state_objects[&id(31)].desc.subobjects[0]
    else {
        panic!("expected DXIL library");
    };
    assert_eq!(stored, &library);

    capture
        .override_event_content(1, 2, id(2), vec![4; 64])
        .unwrap();
    assert_eq!(capture.event_edits[&(1, 2, id(2))], vec![4; 64]);
    let error = capture
        .override_event_content(1, 2, id(2), vec![4; 64])
        .unwrap_err();
    assert!(error.to_string().contains("more than once"), "{error}");
    let error = capture
        .override_event_content(1, 2, id(2), vec![4; 63])
        .unwrap_err();
    assert!(error.to_string().contains("expected 64"), "{error}");
    let error = capture
        .override_event_content(1, 9, id(2), vec![4; 64])
        .unwrap_err();
    assert!(error.to_string().contains("does not exist"), "{error}");
    capture
        .override_event_content(1, 1, id(1), vec![4; 64])
        .unwrap();
    assert_eq!(capture.event_edits[&(1, 1, id(1))], vec![4; 64]);
    capture
        .override_event_content(1, 1, id(4), vec![5; 64])
        .unwrap();
    assert_eq!(capture.event_edits[&(1, 1, id(4))], vec![5; 64]);
    capture
        .override_event_content(1, 3, id(3), vec![6; 64])
        .unwrap();
    let error = capture
        .override_event_content(1, 3, id(3), vec![6; 63])
        .unwrap_err();
    assert!(error.to_string().contains("expected 64"), "{error}");
    let msaa_edit = vec![7u8; msaa_size];
    capture
        .override_event_content(1, 4, id(5), msaa_edit.clone())
        .unwrap();
    assert_eq!(capture.event_edits[&(1, 4, id(5))], msaa_edit);
    let error = capture
        .override_event_content(1, 4, id(5), vec![7; msaa_size - 1])
        .unwrap_err();
    assert!(
        error.to_string().contains(&format!("expected {msaa_size}")),
        "{error}"
    );
}

#[test]
fn capture_rejects_non_direct3d_api() {
    let scratch = Scratch::new("wrong-api");
    let path = scratch.file("vulkan");
    let target = lampas_format::SpoolTarget::temporary();
    let objects = lampas_format::ChunkSpool::new(&target);
    let contents = lampas_format::ChunkSpool::new(&target);
    let recordings = lampas_format::ChunkSpool::new(&target);
    let frames = lampas_format::ChunkSpool::new(&target);
    let sections = [
        lampas_format::Section {
            kind: lampas_format::SectionKind::Objects,
            spool: &objects,
        },
        lampas_format::Section {
            kind: lampas_format::SectionKind::Contents,
            spool: &contents,
        },
        lampas_format::Section {
            kind: lampas_format::SectionKind::Recordings,
            spool: &recordings,
        },
        lampas_format::Section {
            kind: lampas_format::SectionKind::Frames,
            spool: &frames,
        },
    ];
    lampas_format::write(&path, GraphicsApi::Vulkan, &sections).unwrap();
    assert!(matches!(
        Capture::load(&path, Verification::Structural),
        Err(Error::WrongApi(GraphicsApi::Vulkan))
    ));
}

#[test]
fn capture_rejects_duplicate_and_incomplete_record_graphs() {
    let scratch = Scratch::new("malformed");
    let duplicate_resource = vec![
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: buffer_resource("first", 64, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: buffer_resource("second", 64, md::HeapType::Upload),
        },
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-resource", &duplicate_resource),
        Err(Error::DuplicateResource { resource: 1 })
    ));
    let duplicate_pipeline = vec![
        md::Record::Pipeline {
            id: id(2),
            pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
                root_signature: None,
                cs: vec![],
                node_mask: 0,
                cached_pso: vec![],
                flags: 0,
            })),
        },
        md::Record::Pipeline {
            id: id(2),
            pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
                root_signature: None,
                cs: vec![],
                node_mask: 0,
                cached_pso: vec![],
                flags: 0,
            })),
        },
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-pipeline", &duplicate_pipeline),
        Err(Error::DuplicatePipeline { pipeline: 2 })
    ));
    let submission = md::Record::Submission {
        frame: 1,
        submission: md::Submission::Execute {
            queue: id(20),
            commands: Vec::new(),
        },
    };
    let missing_queue = vec![
        md::Record::FrameBegin(1),
        submission.clone(),
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "missing-queue", &missing_queue),
        Err(Error::MissingQueue { queue: 20 })
    ));
    let queue = md::Record::Queue {
        id: id(20),
        queue: md::QueueDesc {
            queue_type: 0,
            priority: 0,
            flags: 0,
            node_mask: 0,
        },
        timestamp_frequency: 1,
    };
    let duplicate_end = vec![
        queue.clone(),
        md::Record::FrameBegin(1),
        submission.clone(),
        md::Record::FrameEnd(1),
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-end", &duplicate_end),
        Err(Error::DuplicateFramePart {
            frame: 1,
            part: "end marker"
        })
    ));
    let duplicate_begin = vec![
        queue.clone(),
        md::Record::FrameBegin(1),
        md::Record::FrameBegin(1),
        submission.clone(),
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-begin", &duplicate_begin),
        Err(Error::DuplicateFrame { frame: 1 })
    ));
    assert!(matches!(
        load_records(&scratch.dir, "frame-zero", &[md::Record::FrameBegin(0)]),
        Err(Error::DuplicateFrame { frame: 0 })
    ));
    let missing_begin = vec![queue.clone(), submission.clone(), md::Record::FrameEnd(1)];
    assert!(matches!(
        load_records(&scratch.dir, "missing-begin", &missing_begin),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "begin marker"
        })
    ));
    let missing_end = vec![queue.clone(), md::Record::FrameBegin(1), submission];
    assert!(matches!(
        load_records(&scratch.dir, "missing-end", &missing_end),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "end marker"
        })
    ));
    let missing_submission = vec![
        queue.clone(),
        md::Record::FrameBegin(1),
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "missing-submission", &missing_submission),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "submission"
        })
    ));
    let descriptor_without_heap = vec![md::Record::Descriptor {
        frame: 1,
        heap: id(9),
        index: 0,
        descriptor: md::Descriptor::Sampler(md::SamplerDesc {
            filter: 0,
            address_u: 0,
            address_v: 0,
            address_w: 0,
            mip_lod_bias: 0.0,
            max_anisotropy: 0,
            comparison_func: 0,
            border_color: md::SamplerBorderColor::Float([0.0; 4]),
            min_lod: 0.0,
            max_lod: 0.0,
            flags: 0,
        }),
    }];
    assert!(matches!(
        load_records(&scratch.dir, "missing-heap", &descriptor_without_heap),
        Err(Error::MissingDescriptorHeap { heap: 9 })
    ));
}

#[test]
fn capture_file_round_trips_extended_feature_records_and_rejects_missing_references() {
    let scratch = Scratch::new("extended");
    let queue = id(13);
    let fence = id(12);
    let query_heap = id(11);
    let signature = id(10);
    let memory_heap = id(7);
    let swapchain = id(14);
    let placed = id(4);
    let reserved = id(5);
    let mut placed_desc = buffer_resource("placed", 64, md::HeapType::Default);
    placed_desc.placement = md::ResourcePlacement::Placed {
        heap: memory_heap,
        offset: 0,
    };
    let mut reserved_desc = buffer_resource("reserved", 64, md::HeapType::Default);
    reserved_desc.placement = md::ResourcePlacement::Reserved;
    let tile_update = md::TileMappingUpdate {
        resource: placed,
        regions: vec![md::TileRegion {
            start: md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            },
            size: md::TileRegionSize {
                num_tiles: 1,
                use_box: false,
                width: 0,
                height: 0,
                depth: 0,
            },
        }],
        heap: Some(memory_heap),
        ranges: vec![md::TileRange {
            flags: 0,
            heap_start_offset: 0,
            tile_count: 1,
        }],
        flags: 0,
        whole_resource: false,
    };
    let records = vec![
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: buffer_resource("upload", 64, md::HeapType::Upload),
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: buffer_resource("output", 64, md::HeapType::Default),
        },
        md::Record::Resource {
            id: placed,
            created: 1,
            resource: placed_desc,
        },
        md::Record::Resource {
            id: reserved,
            created: 1,
            resource: reserved_desc,
        },
        md::Record::Heap {
            id: memory_heap,
            heap: md::HeapDesc {
                size: 65536,
                heap_type: 1,
                cpu_page_property: 0,
                memory_pool: 0,
                creation_node_mask: 1,
                visible_node_mask: 1,
                alignment: 65536,
                flags: 0,
            },
        },
        md::Record::RootSignature {
            id: id(8),
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
                library: None,
            },
        },
        md::Record::CommandSignature {
            id: signature,
            signature: md::CommandSignature {
                root_signature: Some(id(8)),
                byte_stride: 12,
                node_mask: 0,
                arguments: vec![md::IndirectArgument::Dispatch],
            },
        },
        md::Record::QueryHeap {
            id: query_heap,
            heap: md::QueryHeapDesc {
                query_type: 1,
                count: 2,
                node_mask: 0,
                flags: 2,
            },
        },
        md::Record::Fence {
            id: fence,
            fence: md::FenceDesc {
                initial_value: 0,
                flags: 0,
            },
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 10_000_000,
        },
        md::Record::Swapchain {
            id: swapchain,
            swapchain: md::SwapchainDesc {
                width: 64,
                height: 64,
                format: 28,
                stereo: false,
                sample_count: 1,
                sample_quality: 0,
                buffer_usage: 0,
                buffer_count: 2,
                scaling: 0,
                swap_effect: 4,
                alpha_mode: 0,
                flags: 0,
            },
        },
        md::Record::TileMapping {
            frame: 0,
            operation: md::TileMappingOperation::Update(tile_update.clone()),
        },
        md::Record::FrameBegin(1),
        md::Record::FenceValue {
            frame: 1,
            fence,
            value: 4,
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::ResolveSubresource {
                        destination: id(2),
                        destination_subresource: 0,
                        source: placed,
                        source_subresource: 0,
                        format: 28,
                    },
                    md::Command::ExecuteIndirect {
                        command_signature: signature,
                        max_command_count: 1,
                        argument_buffer: id(1),
                        argument_buffer_offset: 0,
                        count_buffer: Some(id(1)),
                        count_buffer_offset: 16,
                    },
                    md::Command::SOSetTargets {
                        start_slot: 0,
                        targets: vec![md::StreamOutputTarget {
                            buffer: id(1),
                            offset: 0,
                            size: 64,
                            filled_size_buffer: id(1),
                            filled_size_offset: 32,
                        }],
                    },
                    md::Command::BeginQuery {
                        heap: query_heap,
                        query_type: 2,
                        index: 0,
                    },
                    md::Command::EndQuery {
                        heap: query_heap,
                        query_type: 2,
                        index: 0,
                    },
                    md::Command::ResolveQueryData {
                        heap: query_heap,
                        query_type: 2,
                        start_index: 0,
                        query_count: 1,
                        destination: id(1),
                        destination_offset: 0,
                    },
                    md::Command::SetPredication {
                        buffer: Some(id(1)),
                        offset: 0,
                        operation: 0,
                    },
                    md::Command::Marker(md::Marker {
                        kind: md::MarkerKind::Set,
                        metadata: 1,
                        data: vec![65],
                    }),
                    md::Command::CopyTiles {
                        resource: reserved,
                        start: md::TileCoordinate {
                            x: 0,
                            y: 0,
                            z: 0,
                            subresource: 0,
                        },
                        region_size: md::TileRegionSize {
                            num_tiles: 1,
                            use_box: false,
                            width: 0,
                            height: 0,
                            depth: 0,
                        },
                        buffer: id(1),
                        buffer_offset: 0,
                        flags: 0,
                    },
                    md::Command::ClearState { pipeline: None },
                ],
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Signal {
                queue,
                fence,
                value: 5,
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Wait {
                queue,
                fence,
                value: 4,
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Marker {
                queue,
                marker: md::Marker {
                    kind: md::MarkerKind::Set,
                    metadata: 1,
                    data: vec![66],
                },
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::UpdateTileMappings {
                queue,
                update: tile_update,
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::CopyTileMappings {
                queue,
                copy: md::TileMappingCopy {
                    destination: placed,
                    destination_coordinate: md::TileCoordinate {
                        x: 0,
                        y: 0,
                        z: 0,
                        subresource: 0,
                    },
                    source: reserved,
                    source_coordinate: md::TileCoordinate {
                        x: 0,
                        y: 0,
                        z: 0,
                        subresource: 0,
                    },
                    region_size: md::TileRegionSize {
                        num_tiles: 1,
                        use_box: false,
                        width: 0,
                        height: 0,
                        depth: 0,
                    },
                    flags: 0,
                },
            },
        },
        md::Record::Present {
            frame: 1,
            present: md::Present {
                swapchain,
                image_index: 0,
                image: id(2),
                sync_interval: 1,
                flags: 0,
            },
        },
        md::Record::FrameEnd(1),
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                heap: query_heap,
                query_type: 2,
                index: 0,
                event: 5,
                counters: 1,
                values: vec![10],
            },
        },
    ];
    let capture = load_records(&scratch.dir, "extended", &records).unwrap();
    assert_eq!(capture.queues.len(), 1);
    assert_eq!(capture.fences.len(), 1);
    assert_eq!(capture.heaps.len(), 1);
    assert_eq!(capture.query_heaps.len(), 1);
    assert_eq!(capture.query_heaps[&query_heap].flags, 2);
    assert_eq!(capture.command_signatures.len(), 1);
    assert_eq!(capture.swapchains.len(), 1);
    assert_eq!(capture.tile_mappings.len(), 1);
    assert_eq!(capture.presented_image(1), Some(id(2)));
    let frame = capture.check_replayable(1).unwrap();
    assert_eq!(frame.submissions.len(), 6);
    assert_eq!(frame.commands().count(), 10);
    assert_eq!(frame.fence_values.get(&fence), Some(&4));
    assert_eq!(frame.query_results[0].values, vec![10]);
    assert_eq!(frame.query_results[0].event, 5);
    assert_eq!(frame.query_results[0].index, 0);
    let validated = validate_text(&capture);
    for expected in [
        "queues 1",
        "fences 1",
        "heaps 1",
        "queryHeaps 1",
        "commandSignatures 1",
        "swapchains 1",
        "queryResults 1",
        "tileMappings 1",
    ] {
        assert!(validated.contains(expected), "{validated}");
    }
    let missing_fence = vec![
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Signal {
                queue,
                fence: id(99),
                value: 1,
            },
        },
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "missing-fence", &missing_fence),
        Err(Error::MissingFence { fence: 99 })
    ));
}

#[test]
fn direct3d_host_writes_enhanced_barriers_and_created_frames_round_trip() {
    let scratch = Scratch::new("writes");
    let queue = id(20);
    let resource = id(1);
    let records = vec![
        md::Record::Resource {
            id: resource,
            resource: buffer_resource("upload", 64, md::HeapType::Upload),
            created: 1,
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::HostWrite {
                resource,
                offset: 8,
                data: vec![1, 2, 3, 4],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::FrameBegin(2),
        md::Record::Submission {
            frame: 2,
            submission: md::Submission::Execute {
                queue,
                commands: vec![md::Command::EnhancedBarriers {
                    barriers: vec![md::EnhancedBarrier::Buffer {
                        resource,
                        offset: 0,
                        size: u64::MAX,
                        sync_before: 1,
                        sync_after: 512,
                        access_before: 0,
                        access_after: 2048,
                    }],
                }],
            },
        },
        md::Record::FrameEnd(2),
    ];
    let capture = load_records(&scratch.dir, "writes", &records).unwrap();
    assert_eq!(capture.resource(resource).unwrap().created, 1);
    assert_eq!(capture.frames[&1].submissions.len(), 1);
    assert_eq!(capture.frames[&2].commands().count(), 1);
    let created_capture = load_records(
        &scratch.dir,
        "created",
        &[
            md::Record::Resource {
                id: id(5),
                resource: buffer_resource("late", 64, md::HeapType::Default),
                created: 2,
            },
            records[1].clone(),
            md::Record::FrameBegin(2),
            md::Record::Submission {
                frame: 2,
                submission: md::Submission::Execute {
                    queue,
                    commands: Vec::new(),
                },
            },
            md::Record::FrameEnd(2),
        ],
    )
    .unwrap();
    assert_eq!(created_capture.resource(id(5)).unwrap().created, 2);

    let bad_write = vec![
        records[0].clone(),
        records[1].clone(),
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::HostWrite {
                resource,
                offset: 60,
                data: vec![1, 2, 3, 4, 5],
            },
        },
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "bad-write", &bad_write),
        Err(Error::Windows(message)) if message.contains("host write")
    ));
    let missing_resource = vec![
        records[1].clone(),
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![md::Command::EnhancedBarriers {
                    barriers: vec![md::EnhancedBarrier::Global {
                        sync_before: 1,
                        sync_after: 1,
                        access_before: 0,
                        access_after: 0,
                    }],
                }],
            },
        },
        md::Record::FrameEnd(1),
    ];
    assert!(load_records(&scratch.dir, "missing", &missing_resource).is_ok());
    let missing_texture = vec![
        records[1].clone(),
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![md::Command::EnhancedBarriers {
                    barriers: vec![md::EnhancedBarrier::Texture {
                        resource: id(99),
                        range: md::BarrierSubresourceRange {
                            index_or_first_mip: u32::MAX,
                            num_mip_levels: 0,
                            first_array_slice: 0,
                            num_array_slices: 0,
                            first_plane: 0,
                            num_planes: 0,
                        },
                        sync_before: 1,
                        sync_after: 1,
                        access_before: 0,
                        access_after: 0,
                        layout_before: 0,
                        layout_after: 2,
                        flags: 0,
                    }],
                }],
            },
        },
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "missing-texture", &missing_texture),
        Err(Error::MissingResource { resource: 99 })
    ));
}

#[test]
fn capture_records_blockers_and_reports_missing_selection() {
    let scratch = Scratch::new("blocker");
    let records = vec![
        md::Record::Queue {
            id: id(20),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(2),
        md::Record::Submission {
            frame: 2,
            submission: md::Submission::Execute {
                queue: id(20),
                commands: Vec::new(),
            },
        },
        md::Record::FrameEnd(2),
        md::Record::Blocker("unsupported command".to_owned()),
        md::Record::Warning("note".to_owned()),
    ];
    let capture = load_records(&scratch.dir, "capture", &records).unwrap();
    assert_eq!(capture.blockers, vec!["unsupported command".to_owned()]);
    assert_eq!(capture.warnings, vec!["note".to_owned()]);
    assert_eq!(capture.frame_indices(), vec![2]);
    assert_eq!(capture.select_frame(None).unwrap(), 2);
    assert!(matches!(
        capture.check_replayable(2),
        Err(Error::Blocker(reason)) if reason == "unsupported command"
    ));
    assert!(frame_resources(&capture, 2).is_empty());
    assert!(capture.chunks > 0);
    assert!(capture.file_bytes > 0);
    assert!(capture.stored_bytes > 0);
}

#[test]
fn capture_file_round_trips_state_objects_stream_pipelines_and_raytracing_commands() {
    let scratch = Scratch::new("raytracing");
    let resource = id(1);
    let root = id(8);
    let state_object = id(9);
    let stream_pipeline = id(10);
    let queue = id(20);
    let subobject = md::StateObject {
        base: None,
        desc: md::StateObjectDesc {
            object_type: 3,
            roots: vec![0, 1],
            subobjects: vec![
                md::StateSubobject::GlobalRootSignature {
                    root_signature: Some(root),
                },
                md::StateSubobject::DxilLibrary {
                    library: vec![1, 2, 3],
                    exports: vec![md::ShaderExport {
                        name: "RayGen".to_owned(),
                        rename: None,
                        flags: 0,
                    }],
                },
                md::StateSubobject::Graphics(Box::new(md::PipelineSubobject::InputLayout(vec![
                    md::InputElement {
                        semantic_name: "POSITION".to_owned(),
                        semantic_index: 0,
                        format: 16,
                        input_slot: 0,
                        aligned_byte_offset: 0,
                        input_slot_class: 0,
                        instance_data_step_rate: 0,
                    },
                ]))),
                md::StateSubobject::Graphics(Box::new(md::PipelineSubobject::IbStripCutValue(1))),
                md::StateSubobject::Graphics(Box::new(
                    md::PipelineSubobject::RenderTargetFormats {
                        num_render_targets: 1,
                        formats: [28, 0, 0, 0, 0, 0, 0, 0],
                    },
                )),
            ],
        },
    };
    let address = md::BufferAddress {
        resource,
        offset: 0,
    };
    let records = vec![
        md::Record::Resource {
            id: resource,
            created: 1,
            resource: buffer_resource("scene", 4096, md::HeapType::Default),
        },
        md::Record::BufferAddress {
            resource,
            address: 0x1000_0000,
        },
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
                library: None,
            },
        },
        md::Record::StateObject {
            id: state_object,
            state_object: subobject,
        },
        md::Record::StateObjectIdentifier(md::StateObjectIdentifier {
            state_object,
            kind: md::IdentifierKind::Shader,
            name: "RayGen".to_owned(),
            data: vec![0xab; 32],
        }),
        md::Record::Pipeline {
            id: stream_pipeline,
            pipeline: md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
                subobjects: vec![
                    md::PipelineSubobject::RootSignature {
                        root_signature: Some(root),
                    },
                    md::PipelineSubobject::MeshShader(vec![4, 5]),
                    md::PipelineSubobject::PixelShader(vec![6]),
                ],
            })),
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::SetStateObject {
                        state_object: Some(state_object),
                    },
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: address,
                            inputs: md::AccelerationStructureInputs::TopLevel {
                                flags: 0,
                                descs_layout: 0,
                                num_descs: 1,
                                instance_descs: Some(address),
                            },
                            source: None,
                            scratch: Some(address),
                            postbuild: vec![md::PostbuildInfo {
                                destination: address,
                                info_type: 0,
                            }],
                        },
                    },
                    md::Command::EmitRaytracingPostbuildInfo {
                        emit: md::AccelerationStructureEmit {
                            destination: address,
                            info_type: 0,
                            sources: vec![address],
                        },
                    },
                    md::Command::CopyRaytracingAccelerationStructure {
                        copy: md::AccelerationStructureCopy {
                            destination: address,
                            source: address,
                            mode: 0,
                        },
                    },
                    md::Command::DispatchRays {
                        desc: md::DispatchRaysDesc {
                            ray_generation: Some(md::BufferRange { address, size: 32 }),
                            miss: None,
                            hit_group: None,
                            callable: None,
                            width: 1,
                            height: 1,
                            depth: 1,
                        },
                    },
                    md::Command::SetProgram {
                        program: md::SetProgram::WorkGraph {
                            program_identifier: md::ProgramIdentifier {
                                opaque_data: [1, 2, 3, 4],
                            },
                            flags: 0,
                            backing_memory: Some(md::BufferRange { address, size: 64 }),
                            node_local_root_arguments_table: None,
                        },
                    },
                    md::Command::DispatchGraph {
                        input: md::DispatchGraphInput::MultiNodeCpu(vec![md::NodeCpuInput {
                            entrypoint_index: 0,
                            num_records: 1,
                            record_stride: 4,
                            records: vec![1, 2, 3, 4],
                        }]),
                    },
                    md::Command::DispatchMesh { x: 1, y: 2, z: 3 },
                ],
            },
        },
        md::Record::FrameEnd(1),
    ];
    let capture = load_records(&scratch.dir, "raytracing", &records).unwrap();
    assert_eq!(capture.state_objects.len(), 1);
    assert_eq!(capture.state_object_identifiers.len(), 1);
    assert_eq!(capture.buffer_addresses.get(&resource), Some(&0x1000_0000));
    assert_eq!(capture.pipelines.len(), 1);
    let summary = summary(&capture);
    for expected in [
        "stateObjects 1",
        "stateObjectIdentifiers 1",
        "bufferAddresses 1",
        "frame 1 commands 8",
    ] {
        assert!(summary.contains(expected), "{summary}");
    }
    let validated = validate_text(&capture);
    assert!(validated.contains("stateObjects 1"), "{validated}");
    assert!(validated.contains("bufferAddresses 1"), "{validated}");

    let missing_state_object = vec![
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![md::Command::SetStateObject {
                    state_object: Some(id(99)),
                }],
            },
        },
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "missing-state-object", &missing_state_object),
        Err(Error::MissingStateObject { state_object: 99 })
    ));

    let bad_association = vec![md::Record::StateObject {
        id: state_object,
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 3,
                roots: vec![0],
                subobjects: vec![md::StateSubobject::SubobjectToExportsAssociation {
                    subobject: 4,
                    exports: vec!["RayGen".to_owned()],
                }],
            },
        },
    }];
    assert!(matches!(
        load_records(&scratch.dir, "bad-association", &bad_association),
        Err(Error::Windows(message)) if message.contains("association")
    ));

    let duplicate_address = vec![
        md::Record::Resource {
            id: resource,
            created: 1,
            resource: buffer_resource("scene", 4096, md::HeapType::Default),
        },
        md::Record::BufferAddress {
            resource,
            address: 0x1000,
        },
        md::Record::BufferAddress {
            resource,
            address: 0x2000,
        },
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-address", &duplicate_address),
        Err(Error::DuplicateBufferAddress { resource: 1 })
    ));
}

#[test]
fn capture_validates_render_pass_atomic_discard_and_meta_commands() {
    let scratch = Scratch::new("remaining-interfaces");
    let payload = |reference| md::MetaCommandPayload {
        data: vec![0u8; 16],
        references: vec![reference],
    };
    let buffer_ref = md::MetaCommandReference::BufferAddress {
        offset: 0,
        address: md::BufferAddress {
            resource: id(1),
            offset: 4,
        },
    };
    let descriptor_ref = md::MetaCommandReference::CpuDescriptor {
        offset: 8,
        descriptor: md::DescriptorRef {
            heap: id(9),
            index: 0,
        },
    };
    let meta_command = md::MetaCommand {
        command_id: [9; 16],
        node_mask: 0,
        initial_dirty_state: 0,
        execution_dirty_state: 0,
        stages: vec![
            md::MetaCommandStage {
                stage: 0,
                structure_size: 16,
                parameters: vec![md::MetaCommandParameter {
                    name: "Source".to_owned(),
                    parameter_type: 2,
                    flags: 0,
                    required_resource_state: 8,
                    structure_offset: 0,
                }],
            },
            md::MetaCommandStage {
                stage: 1,
                structure_size: 16,
                parameters: Vec::new(),
            },
            md::MetaCommandStage {
                stage: 2,
                structure_size: 16,
                parameters: Vec::new(),
            },
        ],
        creation: payload(buffer_ref.clone()),
    };
    let build = |submission_commands: Vec<md::Command>, extra_meta: Option<md::Record>| {
        let mut records = sample_records();
        records.retain(|record| {
            !matches!(
                record,
                md::Record::Submission { .. } | md::Record::FrameBegin(_) | md::Record::FrameEnd(_)
            )
        });
        records.push(md::Record::MetaCommand {
            id: id(50),
            meta_command: meta_command.clone(),
        });
        if let Some(extra) = extra_meta {
            records.push(extra);
        }
        records.push(md::Record::FrameBegin(1));
        records.push(md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands: submission_commands,
            },
        });
        records.push(md::Record::FrameEnd(1));
        records
    };
    let commands = vec![
        md::Command::BeginRenderPass {
            render_targets: vec![md::RenderPassRenderTarget {
                view: md::DescriptorRef {
                    heap: id(9),
                    index: 0,
                },
                beginning: md::RenderPassBeginningAccess::Clear(md::ResourceClear::Color {
                    format: 28,
                    value: [0.0, 0.0, 0.0, 1.0],
                }),
                ending: md::RenderPassEndingAccess::Resolve(md::RenderPassResolve {
                    source: id(3),
                    destination: id(2),
                    subresources: Vec::new(),
                    format: 28,
                    mode: 0,
                    preserve_source: false,
                }),
            }],
            depth_stencil: None,
            flags: 0,
        },
        md::Command::EndRenderPass,
        md::Command::AtomicCopyBuffer {
            destination: id(2),
            destination_offset: 0,
            source: id(1),
            source_offset: 0,
            dependencies: vec![md::AtomicCopyDependency {
                resource: id(1),
                subresource: 0,
                range_begin: 0,
                range_end: 16,
            }],
            wide: true,
        },
        md::Command::DiscardResource {
            resource: id(3),
            region: Some(md::DiscardRegion {
                rects: vec![md::Rect {
                    left: 0,
                    top: 0,
                    right: 4,
                    bottom: 4,
                }],
                first_subresource: 0,
                num_subresources: 1,
            }),
        },
        md::Command::InitializeMetaCommand {
            meta_command: id(50),
            payload: payload(buffer_ref.clone()),
        },
        md::Command::ExecuteMetaCommand {
            meta_command: id(50),
            payload: payload(descriptor_ref),
        },
    ];
    let capture = load_records(&scratch.dir, "valid", &build(commands.clone(), None)).unwrap();
    let summary = summary(&capture);
    assert!(summary.contains("metaCommands 1"), "{summary}");
    let validated = validate_text(&capture);
    assert!(validated.contains("metaCommands 1"), "{validated}");
    assert_eq!(capture.meta_commands.len(), 1);
    let missing_meta = vec![
        md::Command::InitializeMetaCommand {
            meta_command: id(50),
            payload: payload(buffer_ref),
        },
        md::Command::ExecuteMetaCommand {
            meta_command: id(99),
            payload: payload(md::MetaCommandReference::CpuDescriptor {
                offset: 8,
                descriptor: md::DescriptorRef {
                    heap: id(9),
                    index: 0,
                },
            }),
        },
    ];
    assert!(matches!(
        load_records(&scratch.dir, "missing-meta", &build(missing_meta, None)),
        Err(Error::MissingMetaCommand { meta_command: 99 })
    ));
    let duplicate_meta = build(
        Vec::new(),
        Some(md::Record::MetaCommand {
            id: id(50),
            meta_command: meta_command.clone(),
        }),
    );
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-meta", &duplicate_meta),
        Err(Error::DuplicateMetaCommand { meta_command: 50 })
    ));
    let bad_view = vec![md::Command::BeginRenderPass {
        render_targets: vec![md::RenderPassRenderTarget {
            view: md::DescriptorRef {
                heap: id(9),
                index: 3,
            },
            beginning: md::RenderPassBeginningAccess::Discard,
            ending: md::RenderPassEndingAccess::Discard,
        }],
        depth_stencil: None,
        flags: 0,
    }];
    assert!(
        load_records(&scratch.dir, "bad-view", &build(bad_view, None))
            .unwrap_err()
            .to_string()
            .contains("unrecorded descriptor")
    );
    let bad_meta_ref = vec![md::Command::ExecuteMetaCommand {
        meta_command: id(50),
        payload: payload(md::MetaCommandReference::GpuDescriptor {
            offset: 8,
            descriptor: md::DescriptorRef {
                heap: id(9),
                index: 2,
            },
        }),
    }];
    assert!(
        load_records(&scratch.dir, "bad-meta-ref", &build(bad_meta_ref, None))
            .unwrap_err()
            .to_string()
            .contains("unrecorded descriptor")
    );
}

#[test]
fn capture_file_validates_agility_records_and_commands() {
    let scratch = Scratch::new("agility");
    let mut records = sample_records();
    let submission = md::Record::Submission {
        frame: 1,
        submission: md::Submission::Execute {
            queue: id(20),
            commands: vec![
                md::Command::CopyBufferRegions {
                    regions: vec![md::BufferRegionCopy {
                        destination: id(2),
                        destination_offset: 0,
                        source: id(1),
                        source_offset: 0,
                        size: 32,
                    }],
                },
                md::Command::CopyTextureRegions {
                    copies: vec![md::TextureCopyBatch {
                        desc: md::TextureCopyDesc::BufferToTexture {
                            buffer: id(1),
                            texture: id(3),
                            subresource: 0,
                            offset: 0,
                            footprint: md::SubresourceFootprint {
                                format: 28,
                                width: 4,
                                height: 4,
                                depth: 1,
                                row_pitch: 16,
                            },
                        },
                        regions: Vec::new(),
                    }],
                },
                md::Command::CopyResources {
                    pairs: vec![md::ResourceCopyPair {
                        destination: id(2),
                        source: id(1),
                    }],
                },
                md::Command::ClearTextureSubresources {
                    clears: vec![md::ClearTextureDesc {
                        texture: id(3),
                        subresource_index: 0,
                        clear_value: [1; 16],
                        format: 28,
                        region: None,
                    }],
                },
                md::Command::FillBuffers {
                    fills: vec![md::BufferFillDesc {
                        buffer: id(2),
                        offset: 0,
                        fill_value: [2; 16],
                        format: 0,
                        raw_pattern_size_in_bytes: 4,
                        repeat_count: 4,
                    }],
                },
            ],
        },
    };
    records.push(md::Record::ApplicationIdentity(md::ApplicationIdentity {
        executable: "probe.exe".to_owned(),
        name: "Probe".to_owned(),
        version: 1,
        engine: "Engine".to_owned(),
        engine_version: 2,
        app_id: [3; 16],
    }));
    records.push(md::Record::ShaderCacheSession {
        id: id(40),
        desc: md::ShaderCacheSessionDesc::File {
            files: vec![md::ShaderCacheFileDesc {
                types: 3,
                maximum_size_bytes: 1024,
                path: "probe.psdb".to_owned(),
            }],
            flags: 0,
        },
    });
    records.push(md::Record::Pipeline {
        id: id(7),
        pipeline: md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
            subobjects: vec![md::PipelineSubobject::Psdb {
                session: Some(id(40)),
                flags: 0,
            }],
        })),
    });
    records.push(md::Record::PsdbBinding {
        object: id(7),
        binding: Some(md::PsdbBinding {
            session: id(40),
            flags: 0,
        }),
    });
    records.push(md::Record::AnnotationMode(1));
    records.push(md::Record::DriverReportedMessages(true));
    records.push(md::Record::DumpFile(md::DumpFileConfig {
        options: Some(0x41),
        retain: Some(true),
    }));
    records.push(submission);
    let capture = load_records(&scratch.dir, "valid", &records).unwrap();
    assert_eq!(capture.application_identity.as_ref().unwrap().name, "Probe");
    assert_eq!(capture.shader_cache_sessions.len(), 1);
    assert_eq!(capture.annotation_mode, Some(1));
    assert_eq!(capture.driver_messages, Some(true));
    assert_eq!(
        capture.dump_file,
        Some(md::DumpFileConfig {
            options: Some(0x41),
            retain: Some(true),
        })
    );
    assert_eq!(
        capture.psdb_bindings.get(&id(7)),
        Some(&Some(md::PsdbBinding {
            session: id(40),
            flags: 0,
        }))
    );
    let mut missing = records.clone();
    missing.retain(|record| !matches!(record, md::Record::ShaderCacheSession { .. }));
    assert!(matches!(
        load_records(&scratch.dir, "missing-session", &missing),
        Err(Error::MissingShaderCacheSession { session: 40 })
    ));
    let mut bad_binding = records.clone();
    bad_binding.retain(|record| !matches!(record, md::Record::Pipeline { .. }));
    assert!(matches!(
        load_records(&scratch.dir, "missing-psdb-object", &bad_binding),
        Err(Error::MissingObject {
            kind: "pipeline or state object",
            id: 7
        })
    ));
}

#[test]
fn direct3d_linear_algebra_conversion_validates_resource_addresses() {
    let scratch = Scratch::new("linalg");
    let queue = id(20);
    let records = vec![
        md::Record::Resource {
            id: id(1),
            resource: buffer_resource("matrix-a", 256, md::HeapType::Default),
            created: 1,
        },
        md::Record::Resource {
            id: id(2),
            resource: buffer_resource("matrix-b", 256, md::HeapType::Default),
            created: 1,
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![md::Command::LinearAlgebraMatrixConversion {
                    conversions: vec![md::LinearAlgebraMatrixConversion {
                        dest_size: 256,
                        dest_layout: 2,
                        dest_stride: 32,
                        num_rows: 4,
                        num_columns: 8,
                        dest_data_type: 8,
                        destination: md::BufferAddress {
                            resource: id(1),
                            offset: 0,
                        },
                        source: md::BufferAddress {
                            resource: id(2),
                            offset: 0,
                        },
                        source_size: 256,
                        source_data_type: 8,
                        source_layout: 0,
                        source_stride: 32,
                    }],
                }],
            },
        },
        md::Record::FrameEnd(1),
    ];
    let capture = load_records(&scratch.dir, "linalg", &records).unwrap();
    assert_eq!(capture.frames[&1].commands().count(), 1);
    let mut missing = records.clone();
    missing.retain(|record| {
        !matches!(
            record,
            md::Record::Resource {
                id: resource,
                ..
            } if *resource == id(2)
        )
    });
    assert!(matches!(
        load_records(&scratch.dir, "linalg-missing", &missing),
        Err(Error::MissingResource { resource: 2 })
    ));
}

#[test]
fn direct3d_preview_rtas_gpu_copy_descriptors_mlir_and_partial_programs_validate() {
    let scratch = Scratch::new("preview");
    let address = md::BufferAddress {
        resource: id(1),
        offset: 16,
    };
    let limits = md::RtAsClusterLimits {
        max_arg_count: 1,
        max_geometry_index_value: 1,
        max_unique_geometry_index_and_flags_count_per_cluster: 1,
        max_triangle_count_per_cluster: 256,
        max_unique_vertex_index_count_per_cluster: 256,
        max_total_triangle_count: 256,
        max_sum_of_unique_vertex_index_counts: 256,
        max_opacity_micromap_indices_per_cluster: 0,
    };
    let commands = vec![
        md::Command::SetProgram {
            program: md::SetProgram::MlirProgram {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [1, 2, 3, 4],
                },
                flags: 0,
            },
        },
        md::Command::DispatchGraph {
            input: md::DispatchGraphInput::MlirProgram(vec![
                md::MlirProgramBinding {
                    bind_point_index: 0,
                    flags: 0,
                    value: md::MlirProgramBindingValue::GpuVirtualAddress(md::BufferRange {
                        address,
                        size: 64,
                    }),
                },
                md::MlirProgramBinding {
                    bind_point_index: 1,
                    flags: 0,
                    value: md::MlirProgramBindingValue::GpuDescriptor(md::DescriptorRef {
                        heap: id(9),
                        index: 0,
                    }),
                },
                md::MlirProgramBinding {
                    bind_point_index: 2,
                    flags: 0,
                    value: md::MlirProgramBindingValue::Cpu(vec![1, 2, 3]),
                },
            ]),
        },
        md::Command::CopyDescriptors {
            heap_type: 0,
            ranges: vec![md::CopyDescriptorsRange {
                num_descriptors: 2,
                destination: md::DescriptorRef {
                    heap: id(9),
                    index: 2,
                },
                source: md::DescriptorRef {
                    heap: id(9),
                    index: 0,
                },
            }],
        },
        md::Command::EnhancedBarriers {
            barriers: vec![md::EnhancedBarrier::DescriptorHeap {
                descriptor: md::DescriptorRef {
                    heap: id(9),
                    index: 0,
                },
                num_descriptors: 4,
                sync_before: 0x4,
                sync_after: 0x8,
                access_before: 0x10,
                access_after: 0x80,
            }],
        },
        md::Command::ExecuteIndirectRtasOperations {
            flags: 0,
            operations: vec![md::RtAsOperationDesc {
                inputs: md::RtAsOperationInputs::BuildClasFromTriangles {
                    cluster_limits: limits,
                    flags: 0x404,
                    mode: 1,
                    vertex_format: 14,
                    index_format: 2,
                    geometry_index_and_flags_index_format: 2,
                    opacity_micromap_index_format: 2,
                    position_parameter: 8,
                },
                data: md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                    address_resolution_flags: 0,
                    batch_result_data: Some(address),
                    batch_scratch_data: Some(md::BufferAddress {
                        resource: id(2),
                        offset: 0,
                    }),
                    result_address_array: None,
                    result_size_array: None,
                    indirect_argument_array: None,
                    indirect_argument_array_size: None,
                    tools_info: None,
                }),
            }],
        },
    ];
    let records = vec![
        md::Record::Resource {
            id: id(1),
            resource: buffer_resource("indirect", 256, md::HeapType::Default),
            created: 1,
        },
        md::Record::Resource {
            id: id(2),
            resource: buffer_resource("scratch", 256, md::HeapType::Default),
            created: 1,
        },
        md::Record::DescriptorHeap {
            id: id(9),
            heap: md::DescriptorHeapDesc {
                heap_type: 0,
                num_descriptors: 8,
                flags: 1,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md::Record::StateObject {
            id: id(10),
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 0,
                    roots: vec![0, 1, 2, 3, 4, 5, 6, 7],
                    subobjects: vec![
                        md::StateSubobject::GlobalSerializedRootSignature {
                            blob: vec![1, 2, 3],
                        },
                        md::StateSubobject::PartialGraphicsProgram {
                            program_name: "VSOnly".to_owned(),
                            exports: vec!["VSMain".to_owned()],
                            subobjects: vec![0],
                            program_type: 1,
                        },
                        md::StateSubobject::OutputLinkageSignature {
                            elements: vec![md::OutputLinkageElement {
                                semantic_name: "TEXCOORD".to_owned(),
                                semantic_index: 0,
                                start_component: 0,
                                component_count: 2,
                            }],
                        },
                        md::StateSubobject::PrerasterizationOutputLinkageSignature {
                            elements: Vec::new(),
                        },
                        md::StateSubobject::PrerasterizationShadersPartialProgramFields {
                            exclude_ps: false,
                            late_link_input_layout_subobject: true,
                        },
                        md::StateSubobject::PixelShaderPartialProgramFields {
                            line_rasterization_mode: 0,
                            forced_sample_count: 0,
                            alpha_to_coverage_enable: false,
                            dual_source_blend_enable: false,
                            late_link_rasterizer_subobject: true,
                            late_link_blend_subobject: true,
                            late_link_sample_mask_subobject: false,
                            late_link_sample_desc_subobject: false,
                            late_link_depth_stencil_format_subobject: false,
                            late_link_render_target_format_subobject: true,
                            late_link_depth_stencil_subobject: false,
                        },
                        md::StateSubobject::MlirProgram {
                            program_name: "Graph".to_owned(),
                            bytecode: vec![7, 8, 9],
                        },
                        md::StateSubobject::LocalSerializedRootSignature { blob: Vec::new() },
                    ],
                },
            },
        },
        md::Record::Queue {
            id: id(20),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands: commands.clone(),
            },
        },
        md::Record::FrameEnd(1),
    ];
    let capture = load_records(&scratch.dir, "preview", &records).unwrap();
    assert_eq!(capture.frames[&1].commands().count(), commands.len());
    assert!(validate_text(&capture).contains("stateObjects 1"));
    let bad_range_command = md::Command::CopyDescriptors {
        heap_type: 0,
        ranges: vec![md::CopyDescriptorsRange {
            num_descriptors: 4,
            destination: md::DescriptorRef {
                heap: id(9),
                index: 6,
            },
            source: md::DescriptorRef {
                heap: id(9),
                index: 0,
            },
        }],
    };
    let mut invalid = records.clone();
    for record in &mut invalid {
        if let md::Record::Submission {
            submission: md::Submission::Execute { commands, .. },
            ..
        } = record
        {
            commands.retain(|command| {
                !matches!(
                    command,
                    md::Command::CopyDescriptors { .. }
                        | md::Command::ExecuteIndirectRtasOperations { .. }
                )
            });
            commands.push(bad_range_command.clone());
        }
    }
    assert!(
        load_records(&scratch.dir, "bad-range", &invalid)
            .unwrap_err()
            .to_string()
            .contains("exceeds heap capacity")
    );
    let mut missing = records.clone();
    missing.retain(|record| {
        !matches!(
            record,
            md::Record::Resource { id: resource, .. } if *resource == id(2)
        )
    });
    assert!(matches!(
        load_records(&scratch.dir, "missing-resource", &missing),
        Err(Error::MissingResource { resource: 2 })
    ));
}

#[test]
fn capture_file_round_trips_video_objects_and_commands() {
    let scratch = Scratch::new("video");
    let resource = |id_raw: u32, name: &str| md::Record::Resource {
        id: id(id_raw),
        created: 1,
        resource: buffer_resource(name, 64, md::HeapType::Default),
    };
    let processor = md::Record::Video {
        id: id(30),
        object: md::VideoObject::Processor {
            node_mask: 0,
            protected_session: None,
            output: md::VideoProcessOutputStreamDesc {
                format: 103,
                color_space: 0,
                alpha_fill_mode: 0,
                alpha_fill_mode_source_stream_index: 0,
                background_color: [0.0, 0.0, 0.0, 1.0],
                frame_rate: md::VideoRational {
                    numerator: 30,
                    denominator: 1,
                },
                enable_stereo: false,
            },
            inputs: vec![md::VideoProcessInputStreamDesc::default()],
            lut: true,
        },
    };
    let stream = md::VideoProcessInputStream {
        texture: Some(id(1)),
        subresource: 0,
        past_frames: Vec::new(),
        future_frames: Vec::new(),
    };
    let lut = md::VideoLutTransform {
        configuration: md::VideoLutTransformConfiguration {
            config_flags: 1,
            upsampled_chroma_input: 0,
            format_1dlut: 10,
            format_3dlut: 10,
            color_space_3dlut_output: 0,
            interpolation_3dlut: 0,
            dimension_3dlut: 1,
        },
        update_flags: 1,
        csc_matrix: [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0],
        ],
        transform_1dlut: Some(id(3)),
        subresource_1dlut: 0,
        input_spacing_1dlut: None,
        subresource_input_spacing_1dlut: 0,
        transform_3dlut: Some(id(3)),
    };
    let process = md::Command::VideoProcessFrames {
        processor: id(30),
        output: md::VideoProcessOutputArguments {
            streams: [
                md::VideoProcessSubresource {
                    texture: Some(id(2)),
                    subresource: 0,
                },
                md::VideoProcessSubresource {
                    texture: None,
                    subresource: 0,
                },
            ],
            target_rectangle: md::Rect::default(),
        },
        inputs: vec![md::VideoProcessInputArguments {
            streams: [stream.clone(), stream],
            transform: md::VideoProcessTransform::default(),
            flags: 0,
            rate: md::VideoProcessInputRate::default(),
            filter_levels: [0; 32],
            alpha_blending: md::VideoProcessAlphaBlending::default(),
            field_type: 0,
            lut: Some(lut),
        }],
    };
    let records = vec![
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
        resource(1, "input"),
        resource(2, "output"),
        resource(3, "lut"),
        md::Record::Video {
            id: id(31),
            object: md::VideoObject::Decoder {
                desc: md::VideoDecoderDesc::default(),
                protected_session: None,
            },
        },
        md::Record::Video {
            id: id(32),
            object: md::VideoObject::DecoderHeap {
                desc: md::VideoDecoderHeapDesc::default(),
                protected_session: None,
            },
        },
        processor,
        md::Record::Queue {
            id: id(20),
            queue: md::QueueDesc {
                queue_type: 5,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands: vec![process],
            },
        },
        md::Record::FrameEnd(1),
    ];
    let capture = load_records(&scratch.dir, "video", &records).unwrap();
    assert_eq!(capture.video_objects.len(), 3);
    assert!(summary(&capture).contains("video 3"));
    assert!(validate_text(&capture).contains("video 3"));
    let mut missing = records.clone();
    missing.retain(|record| {
        !matches!(
            record,
            md::Record::Video { id: object, .. } if *object == id(30)
        )
    });
    assert!(matches!(
        load_records(&scratch.dir, "video-missing", &missing),
        Err(Error::MissingVideoObject {
            kind: "video processor",
            object: 30
        })
    ));
}

#[test]
fn direct3d_state_object_database_records_validate_and_round_trip() {
    let scratch = Scratch::new("sodb");
    let application = md::StateObjectDatabaseApplication {
        executable: "game.exe".to_owned(),
        name: "Game".to_owned(),
        version: 1,
        engine: "Engine".to_owned(),
        engine_version: 2,
        app_id: Some([5; 16]),
    };
    let pipeline = md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
        subobjects: vec![
            md::PipelineSubobject::SerializedRootSignature(vec![1, 2, 3]),
            md::PipelineSubobject::VertexShader(vec![4, 5, 6]),
        ],
    }));
    let stored_state_object = || md::StateObjectDesc {
        object_type: 2,
        roots: vec![0],
        subobjects: vec![md::StateSubobject::ExistingCollectionByKey {
            key: b"collection.key".to_vec(),
            exports: vec![md::ShaderExport {
                name: "VSMain".to_owned(),
                rename: None,
                flags: 0,
            }],
        }],
    };
    let groups = vec![md::StateObjectDatabaseGroup {
        key: b"group.key".to_vec(),
        version: 4,
    }];
    let records = vec![
        md::Record::StateObject {
            id: id(50),
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 1,
                    roots: Vec::new(),
                    subobjects: Vec::new(),
                },
            },
        },
        md::Record::StateObjectDatabase {
            id: id(60),
            path: "game.sodb".to_owned(),
            desc: md::StateObjectDatabaseDesc {
                flags: 1,
                journal_mode: Some(2),
                busy_timeout_ms: Some(5000),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::SetApplicationDesc {
                application: application.clone(),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::StorePipelineStateDesc {
                key: b"pso.key".to_vec(),
                version: 1,
                pipeline: pipeline.clone(),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::StorePipelineStateDesc1 {
                groups: groups.clone(),
                pipeline: pipeline.clone(),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::StoreStateObjectDesc {
                key: b"so.key".to_vec(),
                version: 2,
                state_object: stored_state_object(),
                parent_key: Some(b"parent.key".to_vec()),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
                groups: groups.clone(),
                state_object: stored_state_object(),
                parent_group_key: Some(b"parent.group".to_vec()),
                created_object: Some(id(50)),
                grow_from_object: None,
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::BeginTransaction { kind: 1 },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::CommitTransaction,
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::BeginTransaction { kind: 0 },
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::RollbackTransaction,
        },
        md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation: md::StateObjectDatabaseOperation::Checkpoint {
                mode: 1,
                journal_mode: 2,
                previous_journal_mode: Some(0),
            },
        },
        md::Record::StateObjectDatabaseCapture(md::StateObjectDatabaseCapture {
            enabled: true,
            path: Some("capture.sodb".to_owned()),
        }),
    ];
    let capture = load_records(&scratch.dir, "sodb", &records).unwrap();
    let database = capture.state_object_databases.get(&id(60)).unwrap();
    assert_eq!(database.path, "game.sodb");
    assert_eq!(database.desc.flags, 1);
    assert_eq!(database.desc.journal_mode, Some(2));
    assert_eq!(database.desc.busy_timeout_ms, Some(5000));
    assert_eq!(database.operations.len(), 10);
    assert_eq!(
        capture.state_object_database_capture,
        Some(md::StateObjectDatabaseCapture {
            enabled: true,
            path: Some("capture.sodb".to_owned()),
        })
    );
    let text = summary(&capture);
    assert!(text.contains("stateObjectDatabases 1"), "{text}");
    assert!(text.contains("stateObjectDatabaseOperations 10"), "{text}");
    let validated = validate_text(&capture);
    assert!(validated.contains("stateObjectDatabases 1"), "{validated}");
    assert!(
        validated.contains("stateObjectDatabaseOperations 10"),
        "{validated}"
    );

    let mut duplicate = records.clone();
    duplicate.push(md::Record::StateObjectDatabase {
        id: id(60),
        path: "other.sodb".to_owned(),
        desc: md::StateObjectDatabaseDesc {
            flags: 0,
            journal_mode: None,
            busy_timeout_ms: None,
        },
    });
    assert!(matches!(
        load_records(&scratch.dir, "sodb-duplicate", &duplicate),
        Err(Error::DuplicateStateObjectDatabase { database: 60 })
    ));

    let missing = vec![md::Record::StateObjectDatabaseOperation {
        database: id(99),
        operation: md::StateObjectDatabaseOperation::CommitTransaction,
    }];
    assert!(matches!(
        load_records(&scratch.dir, "sodb-missing", &missing),
        Err(Error::MissingStateObjectDatabase { database: 99 })
    ));

    let mut empty_key = records.clone();
    empty_key[2] = md::Record::StateObjectDatabaseOperation {
        database: id(60),
        operation: md::StateObjectDatabaseOperation::StorePipelineStateDesc {
            key: Vec::new(),
            version: 1,
            pipeline: pipeline.clone(),
        },
    };
    assert!(
        load_records(&scratch.dir, "sodb-empty-key", &empty_key)
            .unwrap_err()
            .to_string()
            .contains("key is empty")
    );

    let mut empty_group = records.clone();
    empty_group[4] = md::Record::StateObjectDatabaseOperation {
        database: id(60),
        operation: md::StateObjectDatabaseOperation::StorePipelineStateDesc1 {
            groups: vec![md::StateObjectDatabaseGroup {
                key: Vec::new(),
                version: 1,
            }],
            pipeline: pipeline.clone(),
        },
    };
    assert!(
        load_records(&scratch.dir, "sodb-empty-group", &empty_group)
            .unwrap_err()
            .to_string()
            .contains("key is empty")
    );

    let mut inactive_commit = records.clone();
    inactive_commit[7] = md::Record::StateObjectDatabaseOperation {
        database: id(60),
        operation: md::StateObjectDatabaseOperation::CommitTransaction,
    };
    inactive_commit.remove(8);
    assert!(
        load_records(&scratch.dir, "sodb-inactive-commit", &inactive_commit)
            .unwrap_err()
            .to_string()
            .contains("not active")
    );

    let mut double_begin = records.clone();
    double_begin[8] = md::Record::StateObjectDatabaseOperation {
        database: id(60),
        operation: md::StateObjectDatabaseOperation::BeginTransaction { kind: 0 },
    };
    assert!(
        load_records(&scratch.dir, "sodb-double-begin", &double_begin)
            .unwrap_err()
            .to_string()
            .contains("while one is active")
    );

    let mut missing_created = records.clone();
    if let md::Record::StateObjectDatabaseOperation {
        operation: md::StateObjectDatabaseOperation::StoreStateObjectDesc1 { created_object, .. },
        ..
    } = &mut missing_created[6]
    {
        *created_object = Some(id(99));
    }
    assert!(matches!(
        load_records(&scratch.dir, "sodb-missing-created", &missing_created),
        Err(Error::MissingStateObject { state_object: 99 })
    ));

    let empty_collection_key = vec![md::Record::StateObject {
        id: id(52),
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 2,
                roots: vec![0],
                subobjects: vec![md::StateSubobject::ExistingCollectionByKey {
                    key: Vec::new(),
                    exports: Vec::new(),
                }],
            },
        },
    }];
    assert!(
        load_records(
            &scratch.dir,
            "sodb-empty-collection-key",
            &empty_collection_key
        )
        .unwrap_err()
        .to_string()
        .contains("key is empty")
    );
}

#[test]
fn direct3d_video_encode_extension_and_cpu_resolve_validate() {
    let scratch = Scratch::new("video-encode");
    let h264_config = md::VideoEncoderCodecConfiguration::H264 {
        flags: 4,
        direct_mode: 1,
        deblocking_mode: 2,
    };
    let sequence = md::VideoEncoderSequenceControl {
        flags: 0,
        intra_refresh: md::VideoEncoderIntraRefresh {
            mode: 0,
            duration: 0,
        },
        rate_control: md::VideoEncoderRateControl {
            mode: 1,
            flags: 0,
            configuration: Some(md::VideoEncoderRateControlConfig::Cqp(
                md::VideoEncoderCqp {
                    intracoded_qp: 24,
                    prev_ref_qp: 26,
                    bidirectional_ref_qp: 28,
                },
            )),
            target_frame_rate: md::VideoRational {
                numerator: 30,
                denominator: 1,
            },
        },
        resolution: md::VideoEncoderResolution {
            width: 64,
            height: 64,
        },
        layout_mode: 0,
        subregions: md::VideoEncoderSubregionLayout::None,
        gop: md::VideoEncoderGopStructure::H264 {
            gop_length: 1,
            p_picture_period: 1,
            pic_order_cnt_type: 0,
            log2_max_frame_num_minus4: 0,
            log2_max_pic_order_cnt_lsb_minus4: 0,
        },
    };
    let picture_data =
        md::VideoEncoderPictureData::H264(Box::new(md::VideoEncoderH264PictureData {
            flags: 0,
            frame_type: 3,
            pic_parameter_set_id: 0,
            idr_pic_id: 0,
            picture_order_count_number: 0,
            frame_decoding_order_number: 0,
            temporal_layer_index: 0,
            list0_reference_frames: Vec::new(),
            list1_reference_frames: Vec::new(),
            reference_frames: Vec::new(),
            adaptive_ref_pic_marking_mode_flag: 0,
            ref_pic_marking_operations: Vec::new(),
            list0_ref_pic_modifications: Vec::new(),
            list1_ref_pic_modifications: Vec::new(),
            qp_map: Vec::new(),
        }));
    let reference_frames = vec![md::VideoEncoderReferenceFrame {
        texture: Some(id(2)),
        subresource: 0,
    }];
    let base_input = md::VideoEncoderInputArguments {
        sequence,
        picture: md::VideoEncoderPictureControl {
            intra_refresh_frame_index: 0,
            flags: 0,
            data: picture_data.clone(),
            reference_frames: reference_frames.clone(),
        },
        input_frame: Some(id(1)),
        input_subresource: 0,
        current_frame_bitstream_metadata_size: 64,
    };
    let payload = md::VideoParameterPayload::new(
        vec![0; 16],
        vec![md::VideoParameterReference {
            offset: 0,
            resource: id(2),
        }],
    )
    .unwrap();
    let commands = vec![
        md::Command::VideoEncodeFrame {
            encoder: id(30),
            heap: id(31),
            output: md::VideoEncoderOutputArguments {
                bitstream: md::VideoEncoderFullFrameBitstream {
                    buffer: Some(id(3)),
                    frame_start_offset: 0,
                },
                reconstructed_picture: md::VideoEncoderReconstructedPicture {
                    texture: Some(id(4)),
                    subresource: 0,
                },
                output_metadata: md::VideoEncoderMetadataBuffer {
                    buffer: Some(id(5)),
                    offset: 0,
                },
            },
            input: base_input.clone(),
        },
        md::Command::VideoResolveEncoderOutputMetadata {
            input: md::VideoEncoderResolveMetadataInput {
                codec: md::VIDEO_ENCODER_CODEC_H264,
                profile: 0,
                input_format: 103,
                resolution: md::VideoEncoderResolution {
                    width: 64,
                    height: 64,
                },
                hw_metadata: md::VideoEncoderMetadataBuffer {
                    buffer: Some(id(5)),
                    offset: 0,
                },
            },
            output: md::VideoEncoderResolveMetadataOutput {
                resolved_layout: md::VideoEncoderMetadataBuffer {
                    buffer: Some(id(6)),
                    offset: 0,
                },
            },
        },
        md::Command::VideoResolveEncoderOutputMetadata1 {
            input: md::VideoEncoderResolveMetadataInput1 {
                codec: md::VIDEO_ENCODER_CODEC_H264,
                profile: 0,
                input_format: 103,
                resolution: md::VideoEncoderResolution {
                    width: 64,
                    height: 64,
                },
                hw_metadata: md::VideoEncoderMetadataBuffer {
                    buffer: Some(id(5)),
                    offset: 0,
                },
                optional_metadata: 0,
                configuration: Some(h264_config),
            },
            output: md::VideoEncoderResolveMetadataOutput1 {
                resolved_layout: md::VideoEncoderMetadataBuffer {
                    buffer: Some(id(6)),
                    offset: 0,
                },
                output_qp_map: None,
                output_satd_map: None,
                output_bit_allocation_map: None,
                resolved_frame_psnr: None,
                resolved_subregions_psnr: None,
            },
        },
        md::Command::VideoResolveEncoderInputParamLayout {
            input: md::VideoEncoderResolveInputLayoutInput {
                session: md::VideoEncoderInputMapSessionInfo {
                    codec: md::VIDEO_ENCODER_CODEC_H264,
                    profile: 0,
                    level: md::VideoEncoderLevel::H264(4),
                    input_format: 103,
                    resolution: md::VideoEncoderResolution {
                        width: 64,
                        height: 64,
                    },
                    configuration: h264_config,
                    subregion_layout_mode: 0,
                    subregion_layout: md::VideoEncoderSubregionLayout::None,
                },
                data: md::VideoEncoderInputMapData::QuantizationMatrix {
                    quantization_map: Some(id(7)),
                },
            },
            output: md::VideoEncoderResolveInputLayoutOutput {
                layout_buffer: Some(id(8)),
            },
        },
        md::Command::VideoInitializeExtensionCommand {
            extension_command: id(32),
            parameters: payload.clone(),
        },
        md::Command::VideoExecuteExtensionCommand {
            extension_command: id(32),
            parameters: payload.clone(),
        },
        md::Command::VideoSetProtectedSession {
            session: Some(id(90)),
        },
    ];
    let cpu_output = md::VideoEncoderCpuResolveOutput {
        resolved_layout_metadata: md::VideoEncoderCpuResolveBuffer::new(4, vec![1; 4]).unwrap(),
        output_qp_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
        output_satd_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
        output_bit_allocation_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
        resolved_frame_psnr_data: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
        resolved_subregions_psnr_data: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new())
            .unwrap(),
    };
    let records = vec![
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
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: buffer_resource("input", 1024, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: buffer_resource("reference", 1024, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: buffer_resource("bitstream", 1024, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(4),
            created: 1,
            resource: buffer_resource("reconstructed", 1024, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(5),
            created: 1,
            resource: buffer_resource("metadata", 4096, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(6),
            created: 1,
            resource: buffer_resource("resolved", 4096, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(7),
            created: 1,
            resource: buffer_resource("qp-map", 1024, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(8),
            created: 1,
            resource: buffer_resource("layout", 1024, md::HeapType::Default),
        },
        md::Record::ProtectedSession {
            id: id(90),
            session: md::ProtectedSessionDesc {
                node_mask: 0,
                flags: 0,
                protection_type: None,
            },
        },
        md::Record::Video {
            id: id(30),
            object: md::VideoObject::Encoder {
                desc: md::VideoEncoderDesc {
                    node_mask: 0,
                    flags: 0,
                    codec: md::VIDEO_ENCODER_CODEC_H264,
                    profile: 0,
                    input_format: 103,
                    configuration: h264_config,
                    max_motion_estimation_precision: 0,
                },
                protected_session: Some(id(90)),
            },
        },
        md::Record::Video {
            id: id(31),
            object: md::VideoObject::EncoderHeap {
                desc: md::VideoEncoderHeapDesc {
                    node_mask: 0,
                    flags: 0,
                    codec: md::VIDEO_ENCODER_CODEC_H264,
                    profile: 0,
                    level: md::VideoEncoderLevel::H264(4),
                    resolutions: vec![md::VideoEncoderResolution {
                        width: 64,
                        height: 64,
                    }],
                    pow2_downscale_factor: None,
                },
                protected_session: None,
            },
        },
        md::Record::Video {
            id: id(32),
            object: md::VideoObject::ExtensionCommand {
                desc: md::VideoExtensionCommandDesc {
                    node_mask: 0,
                    command_id: [3; 16],
                },
                parameters: payload.clone(),
                protected_session: None,
            },
        },
        md::Record::Queue {
            id: id(20),
            queue: md::QueueDesc {
                queue_type: 5,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands,
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::VideoEncoderCpuResolve {
                encoder: id(30),
                input: md::VideoEncoderCpuResolveInput {
                    resolution: md::VideoEncoderResolution {
                        width: 64,
                        height: 64,
                    },
                    hw_metadata: md::VideoEncoderMetadataBuffer {
                        buffer: Some(id(5)),
                        offset: 0,
                    },
                    optional_metadata: 0,
                    configuration: h264_config,
                },
                output: cpu_output,
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::VideoDeviceExecuteExtensionCommand {
                extension_command: id(32),
                parameters: payload,
                output: md::VideoParameterPayload::new(
                    vec![0; 16],
                    vec![md::VideoParameterReference {
                        offset: 8,
                        resource: id(3),
                    }],
                )
                .unwrap(),
            },
        },
        md::Record::FrameEnd(1),
    ];
    let capture = load_records(&scratch.dir, "encode", &records).unwrap();
    assert_eq!(capture.video_objects.len(), 3);
    let mut missing_reference = records.clone();
    missing_reference.retain(
        |record| !matches!(record, md::Record::Resource { id: resource, .. } if *resource == id(2)),
    );
    assert!(matches!(
        load_records(&scratch.dir, "encode-missing-reference", &missing_reference),
        Err(Error::MissingResource { resource: 2 })
    ));
    let mut mismatched = records.clone();
    for record in &mut mismatched {
        if let md::Record::Video {
            id: object,
            object: md::VideoObject::Encoder { desc, .. },
        } = record
            && *object == id(30)
        {
            desc.configuration = md::VideoEncoderCodecConfiguration::Hevc {
                flags: 0,
                min_luma_cu: 0,
                max_luma_cu: 0,
                min_luma_tu: 0,
                max_luma_tu: 0,
                max_transform_hierarchy_depth_inter: 0,
                max_transform_hierarchy_depth_intra: 0,
            };
        }
    }
    assert!(
        load_records(&scratch.dir, "encode-mismatch", &mismatched)
            .unwrap_err()
            .to_string()
            .contains("configuration does not match codec")
    );
}

#[test]
fn direct3d12_capture_file_loads_dred_faults() {
    let scratch = Scratch::new("fault");
    let mut records = sample_records();
    records.push(md::Record::Fault(md::D3dFaultReport {
        frame: Some(1),
        event: None,
        operation: "GetDeviceRemovedReason".to_owned(),
        reason: 0x887A_0005_u32 as i32,
        device_state: 7,
        breadcrumbs: vec![md::D3dAutoBreadcrumb {
            command_list: "list".to_owned(),
            command_queue: "queue".to_owned(),
            breadcrumb_count: 2,
            last_breadcrumb: Some(1),
            operations: vec![3, 4],
        }],
        page_fault: Some(md::D3dPageFault {
            address: 0x1000,
            flags: 1,
            existing_allocations: vec![md::D3dDredAllocation {
                name: "buffer".to_owned(),
                allocation_type: 34,
            }],
            recent_freed_allocations: Vec::new(),
        }),
        debug_messages: Vec::new(),
        call_stack: lampas_core::CallStack {
            frames: vec![lampas_core::StackFrame {
                module: "probe.exe".to_owned(),
                offset: 0x6600,
            }],
        },
    }));
    let capture = load_records(&scratch.dir, "fault", &records).unwrap();
    assert_eq!(capture.faults.len(), 1);
    assert_eq!(capture.faults[0].operation, "GetDeviceRemovedReason");
    assert_eq!(capture.faults[0].breadcrumbs.len(), 1);
    assert_eq!(
        capture.faults[0]
            .page_fault
            .as_ref()
            .unwrap()
            .existing_allocations[0]
            .name,
        "buffer"
    );
    assert!(summary(&capture).contains("faults 1"));
}

#[test]
fn direct3d12_capture_file_reuses_start_content_and_reports_stats() {
    let scratch = Scratch::new("reuse");
    let mut records = sample_records();
    let stats = lampas_model::ContentCaptureStats {
        captured: 2,
        captured_bytes: 128,
        skipped: 1,
        skipped_bytes: 64,
        reused: 1,
        reused_bytes: 64,
    };
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 1,
        stage: ContentStage::End,
        resource: id(1),
        source: lampas_model::ContentSource::new(1, ContentStage::Start),
    }));
    records.push(md::Record::ContentStats { frame: 1, stats });
    let capture = load_records(&scratch.dir, "reuse", &records).unwrap();
    assert_eq!(
        capture.content(1, id(1), ContentStage::End),
        Some(&[7u8; 64][..])
    );
    assert_eq!(capture.content_stats.get(&1), Some(&stats));
    let end_resources = lampas_direct3d::file::content_end_resources(&capture, 1);
    assert!(end_resources.contains(&id(1)));
    assert!(end_resources.contains(&id(2)));
    let text = summary(&capture);
    assert!(
        text.contains(
            "contentCapture captured=2 capturedBytes=128 skipped=1 skippedBytes=64 reused=1 reusedBytes=64"
        ),
        "{text}"
    );
}

#[test]
fn direct3d12_capture_file_resolves_subresource_fragments_and_saves_storage() {
    let scratch = Scratch::new("subresource-fragments");
    let pattern = |len: usize, seed: u32| -> Vec<u8> {
        let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 24) as u8
            })
            .collect()
    };
    let baseline = pattern(4096, 1);
    let changed_start = pattern(3072, 2);
    let changed_end = pattern(3072, 3);
    let resource = id(30);
    let prepare = |fragmented: bool| {
        let mut records = sample_records();
        records.push(md::Record::Resource {
            id: resource,
            created: 1,
            resource: buffer_resource("partial", 4096, md::HeapType::Default),
        });
        records.push(md::Record::FrameBegin(2));
        records.push(md::Record::Submission {
            frame: 2,
            submission: md::Submission::Execute {
                queue: id(20),
                commands: Vec::new(),
            },
        });
        records.push(md::Record::FrameEnd(2));
        records.push(md::Record::FrameBegin(3));
        records.push(md::Record::Submission {
            frame: 3,
            submission: md::Submission::Execute {
                queue: id(20),
                commands: Vec::new(),
            },
        });
        records.push(md::Record::FrameEnd(3));
        records.push(md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource,
            data: baseline.clone(),
        });
        if fragmented {
            records.push(md::Record::ContentPartReuse(
                lampas_model::ContentPartReuse {
                    frame: 2,
                    stage: ContentStage::Start,
                    resource,
                    offset: 0,
                    len: 1024,
                    total: 4096,
                    source: lampas_model::ContentSource::new(1, ContentStage::Start),
                },
            ));
            records.push(md::Record::ContentPart {
                frame: 2,
                stage: ContentStage::Start,
                resource,
                offset: 1024,
                total: 4096,
                data: changed_start.clone(),
            });
            records.push(md::Record::ContentPartReuse(
                lampas_model::ContentPartReuse {
                    frame: 2,
                    stage: ContentStage::End,
                    resource,
                    offset: 0,
                    len: 1024,
                    total: 4096,
                    source: lampas_model::ContentSource::new(2, ContentStage::Start),
                },
            ));
            records.push(md::Record::ContentPart {
                frame: 2,
                stage: ContentStage::End,
                resource,
                offset: 1024,
                total: 4096,
                data: changed_end.clone(),
            });
            records.push(md::Record::ContentPartReuse(
                lampas_model::ContentPartReuse {
                    frame: 3,
                    stage: ContentStage::Start,
                    resource,
                    offset: 0,
                    len: 4096,
                    total: 4096,
                    source: lampas_model::ContentSource::new(2, ContentStage::End),
                },
            ));
        } else {
            let mut start = baseline[..1024].to_vec();
            start.extend_from_slice(&changed_start);
            let mut end = baseline[..1024].to_vec();
            end.extend_from_slice(&changed_end);
            records.push(md::Record::Content {
                frame: 2,
                stage: ContentStage::Start,
                resource,
                data: start,
            });
            records.push(md::Record::Content {
                frame: 2,
                stage: ContentStage::End,
                resource,
                data: end.clone(),
            });
            records.push(md::Record::Content {
                frame: 3,
                stage: ContentStage::Start,
                resource,
                data: end,
            });
        }
        records
    };
    let with_environment = |mut records: Vec<md::Record>| {
        let mut prepared = vec![md::Record::CaptureEnvironment(
            lampas_core::CaptureEnvironment::current(),
        )];
        prepared.append(&mut records);
        prepared
    };
    let fragment_path = scratch.file("subresource-fragments");
    let fragment_written = write(&fragment_path, &with_environment(prepare(true))).unwrap();
    let capture = Capture::load(&fragment_path, Verification::Complete).unwrap();
    let start = capture.content(2, resource, ContentStage::Start).unwrap();
    assert_eq!(&start[..1024], &baseline[..1024]);
    assert_eq!(&start[1024..], changed_start.as_slice());
    let end = capture.content(2, resource, ContentStage::End).unwrap();
    assert_eq!(&end[..1024], &baseline[..1024]);
    assert_eq!(&end[1024..], changed_end.as_slice());
    assert_eq!(
        capture.content(3, resource, ContentStage::Start).unwrap(),
        end
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, resource, ContentStage::Start))
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, resource, ContentStage::End))
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(3, resource, ContentStage::Start))
    );

    let whole_path = scratch.file("whole-fragments");
    let whole_written = write(&whole_path, &with_environment(prepare(false))).unwrap();
    assert!(
        fragment_written.stats.stored_bytes < whole_written.stats.stored_bytes,
        "fragmented {} bytes, whole {} bytes",
        fragment_written.stats.stored_bytes,
        whole_written.stats.stored_bytes
    );

    let mut missing = prepare(true);
    missing.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource: candidate,
                ..
            } if *candidate == resource
        )
    });
    let error = load_records(&scratch.dir, "missing-fragment", &missing).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("content fragment reuse source is missing"),
        "{error}"
    );

    let mut gap = prepare(true);
    gap.retain(|record| {
        !matches!(
            record,
            md::Record::ContentPart {
                frame: 2,
                stage: ContentStage::Start,
                resource: candidate,
                ..
            } if *candidate == resource
        )
    });
    let error = load_records(&scratch.dir, "gap-fragment", &gap).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("content fragments do not cover the content contiguously"),
        "{error}"
    );
}

#[test]
fn direct3d12_capture_file_resolves_cross_frame_content_reuse_chains() {
    let scratch = Scratch::new("cross-frame-reuse");
    let mut records = sample_records();
    records.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource,
                ..
            } if *resource == id(2)
        )
    });
    records.push(md::Record::FrameBegin(2));
    records.push(md::Record::Submission {
        frame: 2,
        submission: md::Submission::Execute {
            queue: id(20),
            commands: Vec::new(),
        },
    });
    records.push(md::Record::FrameEnd(2));
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::Start,
        resource: id(1),
        source: lampas_model::ContentSource::new(1, ContentStage::Start),
    }));
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::End,
        resource: id(1),
        source: lampas_model::ContentSource::new(2, ContentStage::Start),
    }));
    let capture = load_records(&scratch.dir, "cross-frame-reuse", &records).unwrap();
    assert_eq!(
        capture.content(2, id(1), ContentStage::Start),
        Some(&[7u8; 64][..])
    );
    assert_eq!(
        capture.content(2, id(1), ContentStage::End),
        Some(&[7u8; 64][..])
    );
    assert_eq!(capture.content_reuses_start, BTreeSet::from([(2, id(1))]));
    assert_eq!(
        capture.content_reuses.get(&(2, id(1), ContentStage::Start)),
        Some(&lampas_model::ContentSource::new(1, ContentStage::Start))
    );
    assert!(lampas_direct3d::file::content_end_resources(&capture, 2).contains(&id(1)));
    let stats = lampas_direct3d::file::content_capture_stats(&capture);
    assert_eq!(stats.captured, 2);
    assert_eq!(stats.captured_bytes, 128);
    assert_eq!(stats.reused, 1);
    assert_eq!(stats.reused_bytes, 64);

    let mut invalid = records.clone();
    invalid.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource,
                ..
            } if *resource == id(1)
        )
    });
    let error = load_records(&scratch.dir, "cross-frame-invalid", &invalid).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("content reuse source is missing"),
        "{error}"
    );
}

#[test]
fn capture_file_validates_byte_offset_view_descriptors() {
    let scratch = Scratch::new("byte-offset");
    let heap = id(9);
    let srv = |offset, size, stride, flags, format| md::Descriptor::ShaderResourceView {
        resource: Some(id(1)),
        desc: Some(md::SrvDesc {
            format,
            component_mapping: 0x1688,
            dimension: md::SrvDimension::BufferByteOffset {
                offset,
                size,
                structure_byte_stride: stride,
                flags,
            },
        }),
    };
    let records = |capability: Option<bool>, descriptor: md::Descriptor| {
        let mut records = vec![
            md::Record::Resource {
                id: id(1),
                created: 1,
                resource: buffer_resource("buffer", 64, md::HeapType::Default),
            },
            md::Record::DescriptorHeap {
                id: heap,
                heap: md::DescriptorHeapDesc {
                    heap_type: 2,
                    num_descriptors: 4,
                    flags: 0,
                    node_mask: 0,
                    gpu_start: 0,
                    increment: 0,
                },
            },
            md::Record::Descriptor {
                frame: 1,
                heap,
                index: 0,
                descriptor,
            },
        ];
        if let Some(supported) = capability {
            records.insert(
                0,
                md::Record::ByteOffsetViewsSupport(md::ByteOffsetViewsSupport { supported }),
            );
        }
        records
    };
    let error = load_records(
        &scratch.dir,
        "byte-offset-missing-capability",
        &records(None, srv(16, 16, 0, 0, 41)),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("does not record byte-offset"),
        "{error}"
    );
    let error = load_records(
        &scratch.dir,
        "byte-offset-unsupported",
        &records(Some(false), srv(16, 16, 0, 0, 41)),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("does not support byte-offset"),
        "{error}"
    );
    load_records(
        &scratch.dir,
        "byte-offset-valid",
        &records(Some(true), srv(16, 16, 0, 0, 41)),
    )
    .unwrap();
    for (name, descriptor, expected) in [
        (
            "out-of-range",
            srv(48, 32, 0, 0, 41),
            "exceeds buffer 1 size 64",
        ),
        ("raw-alignment", srv(8, 16, 0, 1, 0), "16-byte aligned"),
        ("raw-size", srv(0, 6, 0, 1, 0), "multiple of 4 bytes"),
        ("raw-stride", srv(0, 16, 4, 1, 0), "zero stride"),
        (
            "structured-size",
            srv(0, 10, 4, 0, 0),
            "multiple of stride 4",
        ),
        (
            "structured-alignment",
            srv(2, 12, 12, 0, 0),
            "not aligned to 4",
        ),
        (
            "structured-format",
            srv(0, 12, 12, 0, 41),
            "must use UNKNOWN format",
        ),
        ("typed-alignment", srv(2, 12, 0, 0, 6), "not aligned to 4"),
        (
            "typed-no-kind",
            srv(0, 10, 0, 0, 0),
            "neither raw, structured nor typed",
        ),
        ("unknown-flags", srv(16, 16, 0, 2, 41), "unknown flags"),
    ] {
        let error = load_records(
            &scratch.dir,
            &format!("byte-offset-{name}"),
            &records(Some(true), descriptor),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains(expected),
            "{name}: expected {expected:?}, got {error}"
        );
    }
    let uav = md::Descriptor::UnorderedAccessView {
        resource: Some(id(1)),
        counter_resource: None,
        desc: Some(md::UavDesc {
            format: 41,
            dimension: md::UavDimension::BufferByteOffset {
                offset: 0,
                size: 16,
                structure_byte_stride: 0,
                counter_offset: 4,
                flags: 0,
            },
        }),
    };
    let error = load_records(
        &scratch.dir,
        "byte-offset-counter-missing",
        &records(Some(true), uav),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("without a counter resource"),
        "{error}"
    );
}
