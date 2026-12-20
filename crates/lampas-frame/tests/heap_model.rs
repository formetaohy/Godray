use lampas_core::{GraphicsApi, ObjectId};
use lampas_frame::access;
use lampas_frame::capture::{FrameOp, ResourceContent};
use lampas_frame::{Capture, EventKind, Frame, ResourceAccess, ResourceSpan};
use lampas_model::vulkan::{
    Buffer, Command, Completeness, ComputePipeline, Content, ContentSnapshot, ContentStage,
    HostDescriptorRange, HostDescriptorWrite, MappingSource, MemoryBinding, Object, PipelineStage,
    QueueInfo, RayTracingPipeline, Recording, ResourceDescriptor, SbtRegion, Shader, ShaderGroup,
    ShaderMapping, Specialization, Submission, SubmissionKind,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn pack_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

fn compute_shader(binding: u32, read_only: bool) -> Vec<u32> {
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
    words.extend(inst(17, &[1]));
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_name("main"));
    entry.push(5);
    words.extend(inst(15, &entry));
    words.extend(inst(21, &[2, 32, 0]));
    words.extend(inst(30, &[3, 2]));
    words.extend(inst(32, &[4, 12, 3]));
    words.extend(inst(71, &[5, 34, 0]));
    words.extend(inst(71, &[5, 33, binding]));
    if read_only {
        words.extend(inst(71, &[5, 24]));
    }
    words.extend(inst(72, &[3, 0, 35, 0]));
    words.extend(inst(59, &[4, 5, 12]));
    words
}

fn buffer(size: u64, memory: MemoryBinding) -> Object {
    Object::Buffer(Buffer {
        size,
        usage: 0,
        usage_flags2: false,
        flags: 0,
        sharing_mode: 0,
        queue_families: Vec::new(),
        external_handle_types: 0,
        device_address_alignment: None,
        memory,
        memory_group: None,
        video_profiles: Vec::new(),
    })
}

fn descriptor_write(
    sequence: u64,
    memory: ObjectId,
    entries: &[(u64, u64, ObjectId)],
) -> HostDescriptorWrite {
    HostDescriptorWrite {
        sequence,
        frame_index: 0,
        samplers: Vec::new(),
        resources: entries
            .iter()
            .map(|(_, size, target)| ResourceDescriptor::Buffer {
                buffer: *target,
                offset: 0,
                size: *size,
                descriptor_type: 7,
                format: 0,
            })
            .collect(),
        ranges: entries
            .iter()
            .map(|(offset, size, _)| HostDescriptorRange {
                memory,
                offset: *offset,
                size: *size,
            })
            .collect(),
    }
}

fn capture_with_mapping(mapping: ShaderMapping) -> Capture {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    capture.queues.insert(
        0,
        QueueInfo {
            id: 0,
            device: 0,
            family: 0,
            index: 0,
        },
    );
    let memory = id(60);
    capture.objects.insert(
        id(20),
        Some(0),
        "heap".to_owned(),
        buffer(
            128,
            MemoryBinding {
                memory: Some(memory),
                offset: 0,
                size: 128,
            },
        ),
    );
    capture.objects.insert(
        id(21),
        Some(0),
        "target".to_owned(),
        buffer(64, MemoryBinding::default()),
    );
    capture.objects.insert(
        id(22),
        Some(0),
        "other".to_owned(),
        buffer(64, MemoryBinding::default()),
    );
    capture.objects.insert(
        id(30),
        Some(0),
        "shader".to_owned(),
        Object::Shader(Shader {
            code: compute_shader(0, true),
        }),
    );
    capture.objects.insert(
        id(31),
        Some(0),
        "pipeline".to_owned(),
        Object::ComputePipeline(ComputePipeline {
            layout: ObjectId::NONE,
            stage: PipelineStage {
                stage: 0x20,
                module: id(30),
                entry_point: "main".to_owned(),
                specialization: Specialization::default(),
                mappings: vec![mapping],
                node: None,
            },
            flags: 0,
            flags2: 0,
            indirect: None,
            subpass_shading: None,
            binaries: Vec::new(),
        }),
    );
    capture
}

fn submit(capture: &mut Capture, sequence: u64, commands: Vec<Command>) {
    capture.seed_commands(1, id(101), commands);
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence,
        queue: 0,
        frame_index: 0,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: id(101),
            recording: 1,
        }],
        waits: Vec::new(),
        signals: Vec::new(),
        fence: ObjectId::NONE,
        counter_pass_index: None,
    }));
}

fn bind_and_dispatch(mapping: ShaderMapping) -> (Capture, Vec<Command>) {
    let capture = capture_with_mapping(mapping);
    let commands = vec![
        Command::BindResourceHeap {
            buffer: id(20),
            offset: 0,
            size: 128,
            reserved_offset: 0,
            reserved_size: 0,
        },
        Command::BindPipeline {
            bind_point: 1,
            pipeline: id(31),
        },
        Command::Dispatch { x: 1, y: 1, z: 1 },
    ];
    (capture, commands)
}

fn dispatch_event(frame: &Frame) -> &lampas_frame::Event {
    frame
        .events
        .iter()
        .find(|event| event.kind == EventKind::Dispatch)
        .expect("dispatch event")
}

fn constant_offset() -> ShaderMapping {
    ShaderMapping {
        descriptor_set: 0,
        first_binding: 0,
        binding_count: 1,
        resource_mask: 0x7fff_ffff,
        push_bank: 0,
        source: MappingSource::ConstantOffset {
            heap_offset: 32,
            heap_array_stride: 0,
            sampler_heap_offset: 0,
            sampler_heap_array_stride: 0,
            sampler: None,
        },
    }
}

fn indirect_address_mapping() -> ShaderMapping {
    ShaderMapping {
        descriptor_set: 0,
        first_binding: 0,
        binding_count: 1,
        resource_mask: 0x7fff_ffff,
        push_bank: 0,
        source: MappingSource::IndirectAddress {
            push_offset: 0,
            address_offset: 0,
        },
    }
}

fn content_buffer(buffer: ObjectId, data: Vec<u8>) -> ResourceContent {
    let mut content = ResourceContent::default();
    content.insert(ContentSnapshot {
        stage: ContentStage::Start,
        layouts: Vec::new(),
        content: Content::Buffer { buffer, data },
        completeness: Completeness::complete(),
    });
    content
}

#[test]
fn descriptor_heap_mappings_resolve_resource_index_and_sbt_reads() {
    let (mut capture, commands) = bind_and_dispatch(constant_offset());
    capture
        .host_descriptor_writes
        .push(descriptor_write(1, id(60), &[(32, 64, id(21))]));
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    let target = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(21))
        .expect("mapped descriptor resource edge");
    assert_eq!(target.access, ResourceAccess::Read);
    assert_eq!(target.span, ResourceSpan::bytes(0, 64));
    assert_ne!(target.detail.reads & access::bits::SHADER_STORAGE_READ, 0);
    assert_eq!(target.detail.writes, access::bits::NONE);
    let heap = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(20))
        .expect("descriptor heap read edge");
    assert_ne!(heap.detail.reads & access::bits::RESOURCE_HEAP_READ, 0);
    assert_eq!(heap.span, ResourceSpan::bytes(32, 64));

    let mapping = ShaderMapping {
        descriptor_set: 0,
        first_binding: 0,
        binding_count: 1,
        resource_mask: 0x7fff_ffff,
        push_bank: 0,
        source: MappingSource::PushIndex {
            heap_offset: 32,
            push_offset: 0,
            heap_index_stride: 32,
            heap_array_stride: 0,
            use_combined_image_sampler_index: false,
            sampler_heap_offset: 0,
            sampler_push_offset: 0,
            sampler_heap_index_stride: 0,
            sampler_heap_array_stride: 0,
            sampler: None,
        },
    };
    let (mut capture, mut commands) = bind_and_dispatch(mapping);
    capture.host_descriptor_writes.push(descriptor_write(
        1,
        id(60),
        &[(32, 32, id(22)), (64, 32, id(21))],
    ));
    commands.insert(
        0,
        Command::PushData {
            offset: 0,
            bank: 0,
            data: 1u32.to_le_bytes().to_vec(),
        },
    );
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    assert!(event.edges.iter().any(|edge| edge.resource == id(21)));
    assert!(!event.edges.iter().any(|edge| edge.resource == id(22)));

    let mapping = ShaderMapping {
        descriptor_set: 0,
        first_binding: 0,
        binding_count: 1,
        resource_mask: 0x7fff_ffff,
        push_bank: 0,
        source: MappingSource::IndirectIndex {
            heap_offset: 32,
            push_offset: 0,
            address_offset: 0,
            heap_index_stride: 32,
            heap_array_stride: 0,
            use_combined_image_sampler_index: false,
            sampler_heap_offset: 0,
            sampler_push_offset: 0,
            sampler_address_offset: 0,
            sampler_heap_index_stride: 0,
            sampler_heap_array_stride: 0,
            sampler: None,
        },
    };
    let (mut capture, mut commands) = bind_and_dispatch(mapping);
    capture.objects.insert(
        id(23),
        Some(0),
        "index".to_owned(),
        buffer(16, MemoryBinding::default()),
    );
    capture.buffer_addresses.insert(id(23), 0x5000);
    capture.contents.insert(
        (0, id(23)),
        content_buffer(id(23), 1u32.to_le_bytes().to_vec()),
    );
    capture.host_descriptor_writes.push(descriptor_write(
        1,
        id(60),
        &[(32, 32, id(22)), (64, 32, id(21))],
    ));
    commands.insert(
        0,
        Command::PushData {
            offset: 0,
            bank: 0,
            data: 0x5000u64.to_le_bytes().to_vec(),
        },
    );
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    assert!(event.edges.iter().any(|edge| edge.resource == id(21)));
    assert!(!event.edges.iter().any(|edge| edge.resource == id(22)));
    let index = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(23))
        .expect("indirect index memory read");
    assert_eq!(index.span, ResourceSpan::bytes(0, 4));
    assert_ne!(index.detail.reads & access::bits::SHADER_STORAGE_READ, 0);

    let mapping = ShaderMapping {
        descriptor_set: 0,
        first_binding: 0,
        binding_count: 1,
        resource_mask: 0x7fff_ffff,
        push_bank: 0,
        source: MappingSource::ShaderRecordIndex {
            heap_offset: 32,
            shader_record_offset: 0,
            heap_index_stride: 32,
            heap_array_stride: 0,
            use_combined_image_sampler_index: false,
            sampler_heap_offset: 0,
            sampler_shader_record_offset: 0,
            sampler_heap_index_stride: 0,
            sampler_heap_array_stride: 0,
            sampler: None,
        },
    };
    let mut capture = capture_with_mapping(mapping.clone());
    capture.objects.insert(
        id(31),
        Some(0),
        "ray-pipeline".to_owned(),
        Object::RayTracingPipeline(RayTracingPipeline {
            layout: ObjectId::NONE,
            stages: vec![PipelineStage {
                stage: 0x100,
                module: id(30),
                entry_point: "main".to_owned(),
                specialization: Specialization::default(),
                mappings: vec![mapping],
                node: None,
            }],
            groups: vec![ShaderGroup {
                kind: 0,
                general: 0,
                closest_hit: 0,
                any_hit: 0,
                intersection: 0,
            }],
            flags: 0,
            flags2: 0,
            max_recursion_depth: 1,
            dynamic_states: Vec::new(),
            libraries: Vec::new(),
            library_interface: None,
            allow_cluster_acceleration_structure: false,
            binaries: Vec::new(),
            nv: false,
        }),
    );
    capture.objects.insert(
        id(24),
        Some(0),
        "sbt".to_owned(),
        buffer(128, MemoryBinding::default()),
    );
    let mut sbt_data = vec![0u8; 64];
    sbt_data[0..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    sbt_data[8..12].copy_from_slice(&1u32.to_le_bytes());
    capture
        .contents
        .insert((0, id(24)), content_buffer(id(24), sbt_data));
    capture.shader_group_handles.insert(
        id(31),
        [(0, (1, vec![1u8, 2, 3, 4, 5, 6, 7, 8]))]
            .into_iter()
            .collect(),
    );
    capture.host_descriptor_writes.push(descriptor_write(
        1,
        id(60),
        &[(32, 32, id(22)), (64, 32, id(21))],
    ));
    let empty = SbtRegion {
        buffer: ObjectId::NONE,
        offset: 0,
        stride: 0,
        size: 0,
    };
    let commands = vec![
        Command::BindResourceHeap {
            buffer: id(20),
            offset: 0,
            size: 128,
            reserved_offset: 0,
            reserved_size: 0,
        },
        Command::BindPipeline {
            bind_point: 1_000_165_000,
            pipeline: id(31),
        },
        Command::TraceRays {
            raygen: SbtRegion {
                buffer: id(24),
                offset: 0,
                stride: 32,
                size: 32,
            },
            miss: empty,
            hit: empty,
            callable: empty,
            width: 4,
            height: 1,
            depth: 1,
        },
    ];
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    assert!(event.edges.iter().any(|edge| edge.resource == id(21)));
    assert!(!event.edges.iter().any(|edge| edge.resource == id(22)));
    let sbt = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(24) && edge.span == ResourceSpan::bytes(8, 4))
        .expect("shader record read");
    assert_ne!(sbt.detail.reads & access::bits::SHADER_STORAGE_READ, 0);

    let (mut capture, mut commands) = bind_and_dispatch(indirect_address_mapping());
    capture.objects.insert(
        id(23),
        Some(0),
        "indirect".to_owned(),
        buffer(16, MemoryBinding::default()),
    );
    capture.objects.insert(
        id(25),
        Some(0),
        "target".to_owned(),
        buffer(64, MemoryBinding::default()),
    );
    capture.buffer_addresses.insert(id(23), 0x5000);
    capture.buffer_addresses.insert(id(25), 0x6000);
    capture.contents.insert(
        (0, id(23)),
        content_buffer(id(23), 0x6000u64.to_le_bytes().to_vec()),
    );
    commands.insert(
        0,
        Command::PushData {
            offset: 0,
            bank: 0,
            data: 0x5000u64.to_le_bytes().to_vec(),
        },
    );
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    assert!(event.edges.iter().any(|edge| edge.resource == id(25)));
    assert_eq!(
        frame.address_patches,
        vec![lampas_frame::heap::AddressPatch {
            buffer: id(23),
            offset: 0,
        }]
    );

    let expanded = access::expand_access_mask(access::bits::SHADER_READ);
    assert_ne!(expanded & access::bits::RESOURCE_HEAP_READ, 0);
    assert_ne!(expanded & access::bits::SAMPLER_HEAP_READ, 0);
    assert_ne!(expanded & access::bits::SHADER_STORAGE_READ, 0);
}

#[test]
fn device_descriptor_writes_copies_and_unsynchronized_operations_update_heap_ownership() {
    let (mut capture, mut commands) = bind_and_dispatch(constant_offset());
    capture
        .host_descriptor_writes
        .push(descriptor_write(1, id(60), &[(32, 32, id(21))]));
    commands.insert(
        0,
        Command::FillBuffer {
            buffer: id(21),
            offset: 0,
            size: 64,
            data: 0,
        },
    );
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    assert!(frame.unordered.iter().any(|span| span.resource == id(21)));

    let (mut capture, mut commands) = bind_and_dispatch(constant_offset());
    capture.objects.insert(
        id(24),
        Some(0),
        "source".to_owned(),
        buffer(
            64,
            MemoryBinding {
                memory: Some(id(61)),
                offset: 0,
                size: 64,
            },
        ),
    );
    capture
        .host_descriptor_writes
        .push(descriptor_write(1, id(61), &[(0, 64, id(21))]));
    commands.insert(
        0,
        Command::CopyBuffer {
            source: id(24),
            destination: id(20),
            regions: vec![lampas_model::vulkan::BufferCopy {
                source_offset: 0,
                destination_offset: 32,
                size: 64,
            }],
        },
    );
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    let target = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(21))
        .expect("device copied descriptor resource edge");
    assert_eq!(target.span, ResourceSpan::bytes(0, 64));
    let heap = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(20))
        .expect("descriptor heap read edge");
    assert_eq!(heap.span, ResourceSpan::bytes(32, 64));

    let (mut capture, mut commands) = bind_and_dispatch(constant_offset());
    capture
        .host_descriptor_writes
        .push(descriptor_write(1, id(60), &[(32, 64, id(21))]));
    commands.insert(
        0,
        Command::FillBuffer {
            buffer: id(20),
            offset: 32,
            size: 64,
            data: 0,
        },
    );
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    assert!(!event.edges.iter().any(|edge| edge.resource == id(21)));
    let heap = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(20))
        .expect("descriptor heap read edge");
    assert_eq!(heap.span, ResourceSpan::bytes(0, 128));
}

fn untyped_heap_shader(write: bool) -> Vec<u32> {
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
    words.extend(inst(17, &[1]));
    words.extend(inst(17, &[5128]));
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_name("main"));
    entry.extend([10, 13]);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[10, 11, 5123]));
    words.extend(inst(71, &[13, 11, 5122]));
    words.extend(inst(19, &[2]));
    words.extend(inst(21, &[3, 32, 0]));
    words.extend(inst(43, &[3, 5, 0]));
    words.extend(inst(4417, &[6, 0]));
    words.extend(inst(4417, &[7, 12]));
    words.extend(inst(5115, &[8, 12]));
    words.extend(inst(29, &[9, 8]));
    words.extend(inst(4418, &[6, 10, 0]));
    words.extend(inst(26, &[11]));
    words.extend(inst(29, &[12, 11]));
    words.extend(inst(4418, &[6, 13, 0]));
    words.extend(inst(30, &[14, 3]));
    words.extend(inst(33, &[15, 2]));
    words.extend(inst(54, &[2, 1, 0, 15]));
    words.extend(inst(248, &[24]));
    words.extend(inst(4419, &[6, 25, 9, 10, 5]));
    words.extend(inst(5119, &[7, 26, 25]));
    words.extend(inst(4419, &[7, 27, 14, 26, 5]));
    if write {
        words.extend(inst(62, &[27, 5]));
    } else {
        words.extend(inst(61, &[3, 28, 27]));
    }
    words.extend(inst(4419, &[6, 29, 12, 13, 5]));
    words.extend(inst(61, &[11, 30, 29]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

#[test]
fn untyped_descriptor_heap_shader_adds_heap_read_and_resource_write_edges() {
    for (write, expected_access) in [
        (true, ResourceAccess::ReadWrite),
        (false, ResourceAccess::Read),
    ] {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.queues.insert(
            0,
            QueueInfo {
                id: 0,
                device: 0,
                family: 0,
                index: 0,
            },
        );
        let memory = id(60);
        capture.objects.insert(
            id(20),
            Some(0),
            "heap".to_owned(),
            buffer(
                128,
                MemoryBinding {
                    memory: Some(memory),
                    offset: 0,
                    size: 128,
                },
            ),
        );
        capture.objects.insert(
            id(19),
            Some(0),
            "sampler-heap".to_owned(),
            buffer(
                128,
                MemoryBinding {
                    memory: Some(id(61)),
                    offset: 0,
                    size: 128,
                },
            ),
        );
        capture.objects.insert(
            id(21),
            Some(0),
            "target".to_owned(),
            buffer(64, MemoryBinding::default()),
        );
        capture.objects.insert(
            id(30),
            Some(0),
            "shader".to_owned(),
            Object::Shader(Shader {
                code: untyped_heap_shader(write),
            }),
        );
        capture.objects.insert(
            id(31),
            Some(0),
            "pipeline".to_owned(),
            Object::ComputePipeline(ComputePipeline {
                layout: ObjectId::NONE,
                stage: PipelineStage {
                    stage: 0x20,
                    module: id(30),
                    entry_point: "main".to_owned(),
                    specialization: Specialization::default(),
                    mappings: Vec::new(),
                    node: None,
                },
                flags: 0,
                flags2: 0,
                indirect: None,
                subpass_shading: None,
                binaries: Vec::new(),
            }),
        );
        capture
            .host_descriptor_writes
            .push(descriptor_write(1, memory, &[(32, 32, id(21))]));
        submit(
            &mut capture,
            2,
            vec![
                Command::BindResourceHeap {
                    buffer: id(20),
                    offset: 0,
                    size: 128,
                    reserved_offset: 0,
                    reserved_size: 0,
                },
                Command::BindSamplerHeap {
                    buffer: id(19),
                    offset: 0,
                    size: 128,
                    reserved_offset: 0,
                    reserved_size: 0,
                },
                Command::BindPipeline {
                    bind_point: 1,
                    pipeline: id(31),
                },
                Command::Dispatch { x: 1, y: 1, z: 1 },
            ],
        );
        let frame = Frame::build(&capture, 0).unwrap();
        let event = dispatch_event(&frame);
        let target = event
            .edges
            .iter()
            .find(|edge| edge.resource == id(21))
            .expect("untyped heap descriptor resource edge");
        assert_eq!(target.access, expected_access);
        assert_eq!(target.span, ResourceSpan::bytes(0, 32));
        if write {
            assert_ne!(target.detail.writes & access::bits::SHADER_STORAGE_WRITE, 0);
        } else {
            assert_eq!(target.detail.writes, access::bits::NONE);
            assert_ne!(target.detail.reads & access::bits::SHADER_STORAGE_READ, 0);
        }
        let resource_heap = event
            .edges
            .iter()
            .find(|edge| edge.resource == id(20))
            .expect("resource heap read edge");
        assert_ne!(
            resource_heap.detail.reads & access::bits::RESOURCE_HEAP_READ,
            0
        );
        assert_eq!(resource_heap.span, ResourceSpan::bytes(0, 128));
        let sampler_heap = event
            .edges
            .iter()
            .find(|edge| edge.resource == id(19))
            .expect("sampler heap read edge");
        assert_ne!(
            sampler_heap.detail.reads & access::bits::SAMPLER_HEAP_READ,
            0
        );
        assert_eq!(sampler_heap.span, ResourceSpan::bytes(0, 128));
    }
}

#[test]
fn descriptor_heap_tensor_descriptors_produce_tensor_edges() {
    use lampas_model::vulkan::Tensor;
    let (mut capture, commands) = bind_and_dispatch(constant_offset());
    capture.objects.insert(
        id(30),
        Some(0),
        "shader".to_owned(),
        Object::Shader(Shader { code: Vec::new() }),
    );
    let tensor = id(70);
    capture.objects.insert(
        tensor,
        Some(0),
        "heap-tensor".to_owned(),
        Object::Tensor(Tensor {
            flags: 0,
            tiling: 1,
            format: 100,
            dimensions: vec![4, 8],
            strides: Vec::new(),
            usage: 0x2,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            memory: MemoryBinding::default(),
        }),
    );
    capture.host_descriptor_writes.push(HostDescriptorWrite {
        sequence: 1,
        frame_index: 0,
        samplers: Vec::new(),
        resources: vec![ResourceDescriptor::Tensor {
            tensor,
            descriptor_type: 1_000_460_000,
            flags: 0,
            format: 100,
        }],
        ranges: vec![HostDescriptorRange {
            memory: id(60),
            offset: 32,
            size: 16,
        }],
    });
    submit(&mut capture, 2, commands);
    let frame = Frame::build(&capture, 0).unwrap();
    let event = dispatch_event(&frame);
    let edge = event
        .edges
        .iter()
        .find(|edge| edge.resource == tensor)
        .expect("tensor heap descriptor edge");
    assert_eq!(edge.access, ResourceAccess::ReadWrite);
    assert_eq!(edge.span, ResourceSpan::Whole);
    assert_ne!(edge.detail.writes & access::bits::SHADER_STORAGE_WRITE, 0);
    let heap = event
        .edges
        .iter()
        .find(|edge| edge.resource == id(20))
        .expect("descriptor heap read edge");
    assert_ne!(heap.detail.reads & access::bits::RESOURCE_HEAP_READ, 0);
}
