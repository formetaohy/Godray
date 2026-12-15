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
        clear: None,
        kind: md::ResourceKind::Buffer { size },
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
        md::Record::Resource {
            id: id(1),
            resource: buffer_resource("upload", 64, md::HeapType::Upload),
        },
        md::Record::Resource {
            id: id(2),
            resource: buffer_resource("output", 64, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(3),
            resource: md::ResourceDesc {
                name: "color".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 1,
                initial_state: 4,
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
                }),
            },
        },
        md::Record::RootSignature {
            id: id(8),
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
            },
        },
        md::Record::DescriptorHeap {
            id: id(9),
            heap: md::DescriptorHeapDesc {
                heap_type: 2,
                num_descriptors: 4,
                flags: 0,
                node_mask: 0,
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
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission {
                queue: 0,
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
    write(&path, records)?;
    Capture::load(&path, Verification::Complete)
}

#[test]
fn capture_file_round_trips_records_and_exposes_queries() {
    let scratch = Scratch::new("roundtrip");
    let capture = load_records(&scratch.dir, "capture", &sample_records()).unwrap();
    assert_eq!(capture.info.as_ref().unwrap().feature_level, 0xc000);
    assert_eq!(capture.info.as_ref().unwrap().executable, "probe.exe");
    assert_eq!(capture.device.as_ref().unwrap().name, "adapter");
    assert_eq!(capture.device.as_ref().unwrap().adapter_luid, 3);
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
    assert_eq!(submission.queue, 0);
    assert_eq!(submission.commands.len(), 4);
    assert!(matches!(
        capture.check_replayable(9),
        Err(Error::MissingFrame { frame: 9 })
    ));
    let summary = summary(&capture);
    for expected in [
        "graphics Direct3D 12",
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
    assert!(validated.contains("descriptors 1"), "{validated}");
    assert!(validated.contains("frames 1"), "{validated}");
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
            resource: buffer_resource("first", 64, md::HeapType::Default),
        },
        md::Record::Resource {
            id: id(1),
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
        submission: md::Submission {
            queue: 0,
            commands: Vec::new(),
        },
    };
    let duplicate_submission = vec![
        md::Record::FrameBegin(1),
        submission.clone(),
        submission.clone(),
        md::Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-submission", &duplicate_submission),
        Err(Error::DuplicateFrame { frame: 1 })
    ));
    let duplicate_begin = vec![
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
    let missing_begin = vec![submission.clone(), md::Record::FrameEnd(1)];
    assert!(matches!(
        load_records(&scratch.dir, "missing-begin", &missing_begin),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "begin marker"
        })
    ));
    let missing_end = vec![md::Record::FrameBegin(1), submission];
    assert!(matches!(
        load_records(&scratch.dir, "missing-end", &missing_end),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "end marker"
        })
    ));
    let missing_submission = vec![md::Record::FrameBegin(1), md::Record::FrameEnd(1)];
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
            border_color: [0.0; 4],
            min_lod: 0.0,
            max_lod: 0.0,
        }),
    }];
    assert!(matches!(
        load_records(&scratch.dir, "missing-heap", &descriptor_without_heap),
        Err(Error::MissingDescriptorHeap { heap: 9 })
    ));
}

#[test]
fn capture_records_blockers_and_reports_missing_selection() {
    let scratch = Scratch::new("blocker");
    let records = vec![
        md::Record::FrameBegin(2),
        md::Record::Submission {
            frame: 2,
            submission: md::Submission {
                queue: 0,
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
