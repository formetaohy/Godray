use lampas_core::{GraphicsApi, ObjectId};
use lampas_frame::capture::FrameOp;
use lampas_frame::{Capture, Frame};
use lampas_image::ClearValue;
use lampas_model::vulkan::{
    Acquire, Buffer, BufferBarrier, BufferCopy, BufferImageCopy, Command, EventDependency,
    HostEvent, HostEventKind, HostWrite, Image, ImageBarrier, MemoryBinding, Object, QueueInfo,
    Recording, Semaphore, SemaphoreSignal, SparseBind, StdBlob, Submission, SubmissionKind,
    SubresourceLayers, SubresourceRange, VideoDecode, VideoDecodeH264Picture, VideoDecodePicture,
    VideoEncode, VideoEncodeH264Picture, VideoEncodePicture, VideoPictureResource,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn buffer() -> ObjectId {
    id(21)
}

fn second_buffer() -> ObjectId {
    id(22)
}

fn image() -> ObjectId {
    id(23)
}

fn semaphore() -> ObjectId {
    id(31)
}

fn sync_event() -> ObjectId {
    id(32)
}

fn base_capture() -> Capture {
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
    capture.queues.insert(
        1,
        QueueInfo {
            id: 1,
            device: 0,
            family: 1,
            index: 0,
        },
    );
    for raw in [21, 22] {
        capture.objects.insert(
            id(raw),
            Some(0),
            format!("buffer-{raw}"),
            Object::Buffer(Buffer {
                size: 2048,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,

                memory: MemoryBinding::default(),

                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
    }
    capture.objects.insert(
        image(),
        Some(0),
        "image".to_owned(),
        Object::Image(Image {
            extent: [16, 16, 1],
            format: 37,
            external_format: None,
            external_properties: None,
            migration_format: None,
            migration_sampled: false,
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            usage: 0,
            flags: 0,
            tiling: 0,
            image_type: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            view_formats: Vec::new(),
            stencil_usage: None,
            external_handle_types: 0,
            downsample_factors: None,
            optical_flow_usage: None,
            tiling_control: None,
            compression: None,

            initial_layout: 0,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        }),
    );
    capture.objects.insert(
        semaphore(),
        Some(0),
        "semaphore".to_owned(),
        Object::Semaphore(Semaphore {
            timeline: false,
            initial_value: 0,
        }),
    );
    capture
}

fn submit(
    capture: &mut Capture,
    sequence: u64,
    queue: u32,
    frame: u32,
    recording: u32,
    commands: Vec<Command>,
    waits: Vec<SemaphoreSignal>,
    signals: Vec<SemaphoreSignal>,
) {
    capture.seed_commands(recording, id(100 + recording), commands);
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence,
        queue,
        frame_index: frame,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: id(100 + recording),
            recording,
        }],
        waits,
        signals,
        fence: ObjectId::NONE,
        counter_pass_index: None,
    }));
}

fn fill(target: ObjectId) -> Command {
    Command::FillBuffer {
        buffer: target,
        offset: 0,
        size: 16,
        data: 0,
    }
}

fn signal(target: ObjectId) -> SemaphoreSignal {
    SemaphoreSignal {
        semaphore: target,
        value: 0,
        stage_mask: 0,
        device_index: 0,
    }
}

fn signal_value(target: ObjectId, value: u64) -> SemaphoreSignal {
    SemaphoreSignal {
        semaphore: target,
        value,
        stage_mask: 0,
        device_index: 0,
    }
}

fn make_timeline(capture: &mut Capture, target: ObjectId) {
    capture.objects.insert(
        target,
        Some(0),
        format!("timeline-{}", target.raw()),
        Object::Semaphore(Semaphore {
            timeline: true,
            initial_value: 0,
        }),
    );
}

fn unordered_resources(capture: &Capture, frame: u32) -> Vec<ObjectId> {
    let built = Frame::build(capture, frame).unwrap();
    built.unordered.iter().map(|span| span.resource).collect()
}

fn host_write(sequence: u64, frame: u32) -> FrameOp {
    FrameOp::HostWrite(HostWrite {
        sequence,
        frame_index: frame,
        resource: buffer(),
        offset: 0,
        memory: ObjectId::NONE,
        memory_offset: 0,
        data: vec![0; 8],
    })
}

fn copy_buffer(source: ObjectId, destination: ObjectId) -> Command {
    Command::CopyBuffer {
        source,
        destination,
        regions: vec![BufferCopy {
            source_offset: 0,
            destination_offset: 0,
            size: 16,
        }],
    }
}

fn copy_image_to_buffer(target: ObjectId) -> Command {
    Command::CopyBufferImage {
        buffer: target,
        image: image(),
        layout: 0,
        to_image: false,
        regions: vec![BufferImageCopy {
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image_subresource: SubresourceLayers {
                aspect: 1,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            },
            image_offset: [0, 0, 0],
            image_extent: [16, 16, 1],
        }],
    }
}

fn acquire(sequence: u64, frame: u32, semaphore: Option<ObjectId>) -> FrameOp {
    FrameOp::Acquire(Acquire {
        sequence,
        queue: 0,
        swapchain: ObjectId::NONE,
        image: ObjectId::NONE,
        image_index: 0,
        semaphore,
        device_mask: 1,
        frame_index: frame,
    })
}

fn sparse_bind(sequence: u64, frame: u32) -> FrameOp {
    FrameOp::SparseBind(SparseBind {
        sequence,
        queue: 0,
        frame_index: frame,
        resource_device_index: 0,
        memory_device_index: 0,
        buffers: Vec::new(),
        opaque_images: Vec::new(),
        images: Vec::new(),
        waits: Vec::new(),
        signals: Vec::new(),
    })
}

fn sequences(capture: &Capture, frame: u32) -> Vec<u64> {
    capture
        .frame_ops_for(frame)
        .map(FrameOp::sequence)
        .collect()
}

fn multi_frame_capture() -> Capture {
    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        1,
        1,
        2,
        vec![fill(buffer())],
        Vec::new(),
        vec![signal(semaphore())],
    );
    submit(
        &mut capture,
        3,
        0,
        2,
        3,
        vec![fill(second_buffer())],
        vec![signal(semaphore())],
        Vec::new(),
    );
    submit(
        &mut capture,
        4,
        1,
        3,
        4,
        vec![copy_buffer(buffer(), second_buffer())],
        Vec::new(),
        Vec::new(),
    );
    capture
}

fn ownership_barrier(source_queue_family: u32, destination_queue_family: u32) -> Command {
    Command::Barrier {
        dependency_flags: 0,
        memory_barriers: Vec::new(),
        buffer_barriers: Vec::new(),
        image_barriers: vec![ImageBarrier {
            image: Some(image()),
            old_layout: 0,
            new_layout: 0,
            range: SubresourceRange {
                aspect: 1,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
            source_stage: 0,
            source_access: 0,
            source_access_3: 0,
            destination_stage: 0,
            destination_access: 0,
            destination_access_3: 0,
            source_queue_family,
            destination_queue_family,
        }],
        tensor_barriers: Vec::new(),
        sync2: false,
    }
}

fn clear_image() -> Command {
    Command::ClearColorImage {
        image: image(),
        layout: 0,
        value: ClearValue::ZERO,
        ranges: vec![SubresourceRange {
            aspect: 1,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        }],
    }
}

#[test]
fn previous_frame_unsynchronized_writes_conflict_with_next_frame_access() {
    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![copy_image_to_buffer(buffer())],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        1,
        1,
        2,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    assert!(unordered_resources(&capture, 1).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![Command::UpdateBuffer {
            buffer: buffer(),
            offset: 0,
            data: vec![0; 16],
        }],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        1,
        1,
        2,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    assert!(unordered_resources(&capture, 1).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![clear_image()],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        1,
        1,
        2,
        vec![copy_image_to_buffer(buffer())],
        Vec::new(),
        Vec::new(),
    );
    assert!(unordered_resources(&capture, 1).contains(&image()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![fill(buffer()), copy_buffer(buffer(), second_buffer())],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        1,
        1,
        2,
        vec![copy_buffer(buffer(), second_buffer())],
        Vec::new(),
        Vec::new(),
    );
    assert!(unordered_resources(&capture, 1).contains(&buffer()));

    let mut capture = base_capture();
    capture.objects.insert(
        id(33),
        Some(0),
        "second-semaphore".to_owned(),
        Object::Semaphore(Semaphore {
            timeline: false,
            initial_value: 0,
        }),
    );
    let read = || copy_buffer(buffer(), second_buffer());
    submit(
        &mut capture,
        1,
        1,
        0,
        1,
        vec![read()],
        Vec::new(),
        vec![signal(semaphore())],
    );
    submit(
        &mut capture,
        2,
        1,
        0,
        2,
        vec![read()],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        3,
        1,
        0,
        3,
        vec![read()],
        vec![signal(id(33))],
        Vec::new(),
    );
    submit(
        &mut capture,
        4,
        0,
        0,
        4,
        vec![fill(buffer())],
        vec![signal(semaphore())],
        vec![signal(id(33))],
    );
    assert!(unordered_resources(&capture, 0).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        0,
        0,
        2,
        vec![copy_buffer(buffer(), second_buffer())],
        Vec::new(),
        Vec::new(),
    );
    assert!(unordered_resources(&capture, 0).contains(&buffer()));
}

#[test]
fn frame_frontier_orders_synchronized_waits_signals_and_ownership() {
    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        1,
        1,
        vec![fill(buffer())],
        Vec::new(),
        vec![signal(semaphore())],
    );
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 2,
        frame_index: 1,
        kind: HostEventKind::SemaphoreWait {
            semaphores: vec![(semaphore(), 0)],
        },
    }));
    capture.frame_ops.push(host_write(3, 1));
    assert!(!unordered_resources(&capture, 1).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        1,
        1,
        vec![
            fill(buffer()),
            Command::SetEvent {
                event: sync_event(),
                dependency: Some(EventDependency {
                    dependency_flags: 0,
                    source_stage: 0,
                    destination_stage: 0,
                    memory_barriers: Vec::new(),
                    buffer_barriers: Vec::new(),
                    image_barriers: Vec::new(),
                    tensor_barriers: Vec::new(),
                }),
                sync2: false,
            },
        ],
        Vec::new(),
        Vec::new(),
    );
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 2,
        frame_index: 1,
        kind: HostEventKind::EventWait {
            event: sync_event(),
        },
    }));
    capture.frame_ops.push(host_write(3, 1));
    assert!(!unordered_resources(&capture, 1).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 2,
        frame_index: 1,
        kind: HostEventKind::QueueIdle { queue: 0 },
    }));
    capture.frame_ops.push(host_write(3, 1));
    assert!(!unordered_resources(&capture, 1).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        1,
        1,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    capture.frame_ops.push(FrameOp::SparseBind(SparseBind {
        sequence: 2,
        queue: 0,
        frame_index: 1,
        resource_device_index: 0,
        memory_device_index: 0,
        buffers: Vec::new(),
        opaque_images: Vec::new(),
        images: Vec::new(),
        waits: Vec::new(),
        signals: vec![signal(semaphore())],
    }));
    submit(
        &mut capture,
        3,
        1,
        1,
        2,
        vec![fill(buffer())],
        vec![signal(semaphore())],
        Vec::new(),
    );
    assert!(!unordered_resources(&capture, 1).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence: 2,
        queue: 0,
        frame_index: 0,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: Vec::new(),
        waits: Vec::new(),
        signals: vec![signal(semaphore())],
        fence: ObjectId::NONE,
        counter_pass_index: None,
    }));
    submit(
        &mut capture,
        3,
        1,
        0,
        3,
        vec![copy_buffer(buffer(), second_buffer())],
        vec![signal(semaphore())],
        Vec::new(),
    );
    assert!(!unordered_resources(&capture, 0).contains(&buffer()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![clear_image(), ownership_barrier(0, 1)],
        Vec::new(),
        vec![signal(semaphore())],
    );
    submit(
        &mut capture,
        2,
        1,
        1,
        2,
        vec![ownership_barrier(0, 1), clear_image()],
        vec![signal(semaphore())],
        Vec::new(),
    );
    assert!(!unordered_resources(&capture, 1).contains(&image()));

    let mut capture = base_capture();
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![clear_image(), ownership_barrier(0, 1)],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        1,
        1,
        2,
        vec![ownership_barrier(0, 1), clear_image()],
        Vec::new(),
        Vec::new(),
    );
    assert!(unordered_resources(&capture, 1).contains(&image()));
}

#[test]
fn cross_frame_timeline_multi_candidate_waits_use_minimum_signal_value() {
    let mut capture = base_capture();
    make_timeline(&mut capture, semaphore());
    submit(
        &mut capture,
        1,
        1,
        0,
        1,
        vec![fill(buffer())],
        Vec::new(),
        vec![signal_value(semaphore(), 1)],
    );
    submit(
        &mut capture,
        2,
        1,
        0,
        2,
        vec![fill(second_buffer())],
        Vec::new(),
        vec![signal_value(semaphore(), 2)],
    );
    submit(
        &mut capture,
        3,
        0,
        1,
        3,
        vec![copy_buffer(buffer(), second_buffer())],
        vec![signal_value(semaphore(), 1)],
        Vec::new(),
    );
    let built = Frame::build(&capture, 1).unwrap();
    assert!(
        !built.unordered.iter().any(|span| span.resource == buffer()),
        "{:?}",
        built.unordered
    );
    assert!(
        built
            .unordered
            .iter()
            .any(|span| span.resource == second_buffer()),
        "{:?}",
        built.unordered
    );
}

#[test]
fn in_frame_timeline_multi_candidate_waits_use_minimum_signal_value() {
    let mut capture = base_capture();
    make_timeline(&mut capture, semaphore());
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![copy_buffer(buffer(), second_buffer())],
        vec![signal_value(semaphore(), 1)],
        Vec::new(),
    );
    submit(
        &mut capture,
        2,
        1,
        0,
        2,
        vec![fill(buffer())],
        Vec::new(),
        vec![signal_value(semaphore(), 1)],
    );
    submit(
        &mut capture,
        3,
        1,
        0,
        3,
        vec![fill(second_buffer())],
        Vec::new(),
        vec![signal_value(semaphore(), 2)],
    );
    let built = Frame::build(&capture, 0).unwrap();
    assert!(
        !built.unordered.iter().any(|span| span.resource == buffer()),
        "{:?}",
        built.unordered
    );
    assert!(
        built
            .unordered
            .iter()
            .any(|span| span.resource == second_buffer()),
        "{:?}",
        built.unordered
    );
}

#[test]
fn frame_analysis_stays_consistent_across_frames_sparse_ops_and_large_submission_counts() {
    let sequential = multi_frame_capture();
    let mut sequential_results = Vec::new();
    for frame in 0..4 {
        sequential_results.push(Frame::build(&sequential, frame).unwrap().unordered);
    }
    for frame in 0..4 {
        let fresh = multi_frame_capture();
        assert_eq!(
            Frame::build(&fresh, frame).unwrap().unordered,
            sequential_results[frame as usize],
            "frame {frame}"
        );
    }
    assert_eq!(
        Frame::build(&sequential, 1).unwrap().unordered,
        sequential_results[1]
    );
    assert!(
        sequential_results[1]
            .iter()
            .any(|span| span.resource == buffer())
    );
    assert!(
        !sequential_results[2]
            .iter()
            .any(|span| span.resource == buffer())
    );

    let mut capture = base_capture();
    capture.frame_ops.push(acquire(1, 0, Some(semaphore())));
    capture.frame_ops.push(sparse_bind(2, 0));
    submit(
        &mut capture,
        3,
        0,
        0,
        1,
        vec![fill(buffer())],
        Vec::new(),
        Vec::new(),
    );
    submit(
        &mut capture,
        4,
        0,
        1,
        2,
        vec![fill(buffer())],
        vec![signal(semaphore())],
        Vec::new(),
    );
    assert_eq!(sequences(&capture, 1), vec![1, 2, 4]);
    capture.frame_ops.push(sparse_bind(5, 1));
    assert_eq!(sequences(&capture, 1), vec![1, 2, 4, 5]);
    capture.frame_ops.push(acquire(6, 1, Some(semaphore())));
    assert_eq!(sequences(&capture, 1), vec![2, 4, 5, 6]);

    let mut capture = base_capture();
    for sequence in 1..=20_000u64 {
        let target = id(100_000 + sequence as u32);
        capture.objects.insert(
            target,
            Some(0),
            format!("buffer-{sequence}"),
            Object::Buffer(Buffer {
                size: 16,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,

                memory: MemoryBinding::default(),

                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        submit(
            &mut capture,
            sequence,
            0,
            0,
            sequence as u32,
            vec![fill(target)],
            Vec::new(),
            Vec::new(),
        );
    }
    let built = Frame::build(&capture, 0).unwrap();
    assert!(built.unordered.is_empty());
    assert!(
        !built
            .warnings
            .iter()
            .any(|warning| warning.contains("node count"))
    );
}

#[test]
fn remaining_array_layers_copy_resolves_against_image_array_layers() {
    let mut capture = base_capture();
    let mut object = capture.objects.get(image()).unwrap().object.clone();
    if let Object::Image(image) = &mut object {
        image.array_layers = 3;
    }
    capture
        .objects
        .insert(image(), Some(0), "image".to_owned(), object);
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![Command::CopyBufferImage {
            buffer: buffer(),
            image: image(),
            layout: 0,
            to_image: true,
            regions: vec![BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: SubresourceLayers {
                    aspect: 1,
                    mip_level: 0,
                    base_array_layer: 1,
                    layer_count: u32::MAX,
                },
                image_offset: [0, 0, 0],
                image_extent: [16, 16, 1],
            }],
        }],
        Vec::new(),
        Vec::new(),
    );
    let built = Frame::build(&capture, 0).unwrap();
    let event = built
        .events
        .iter()
        .find(|event| event.label.starts_with("CopyBufferToImage"))
        .expect("copy event");
    let buffer_edge = event
        .edges
        .iter()
        .find(|edge| edge.resource == buffer())
        .expect("buffer edge");
    assert_eq!(
        buffer_edge.span,
        lampas_frame::ResourceSpan::Bytes {
            offset: 0,
            size: 2048
        }
    );
}

#[test]
fn previous_frame_synchronization_chain_orders_next_frame_access() {
    let mut capture = base_capture();
    let semaphore_two = id(33);
    let semaphore_three = id(34);
    for semaphore in [semaphore_two, semaphore_three] {
        capture.objects.insert(
            semaphore,
            Some(0),
            format!("semaphore-{}", semaphore.raw()),
            Object::Semaphore(Semaphore {
                timeline: false,
                initial_value: 0,
            }),
        );
    }
    submit(
        &mut capture,
        1,
        1,
        0,
        1,
        vec![fill(buffer())],
        Vec::new(),
        vec![signal(semaphore())],
    );
    submit(
        &mut capture,
        2,
        0,
        0,
        2,
        vec![fill(second_buffer())],
        vec![signal(semaphore())],
        vec![signal(semaphore_two)],
    );
    submit(
        &mut capture,
        3,
        0,
        1,
        3,
        vec![copy_buffer(buffer(), second_buffer())],
        Vec::new(),
        vec![signal(semaphore_three)],
    );
    let built = Frame::build(&capture, 1).unwrap();
    assert!(
        !built.unordered.iter().any(|span| span.resource == buffer()),
        "{:?}",
        built.unordered
    );
}

fn image_region_capture(overlap: bool) -> Capture {
    let mut capture = base_capture();
    let mut object = capture.objects.get(image()).unwrap().object.clone();
    if let Object::Image(image) = &mut object {
        image.extent = [32, 32, 1];
    }
    capture
        .objects
        .insert(image(), Some(0), "image".to_owned(), object);
    let region = |x: i32, y: i32| BufferImageCopy {
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image_subresource: SubresourceLayers {
            aspect: 1,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        image_offset: [x, y, 0],
        image_extent: [16, 16, 1],
    };
    let second = if overlap { (0, 0) } else { (16, 16) };
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![
            Command::CopyBufferImage {
                buffer: buffer(),
                image: image(),
                layout: 0,
                to_image: true,
                regions: vec![region(0, 0)],
            },
            Command::CopyBufferImage {
                buffer: buffer(),
                image: image(),
                layout: 0,
                to_image: true,
                regions: vec![region(second.0, second.1)],
            },
        ],
        Vec::new(),
        Vec::new(),
    );
    capture
}

#[test]
fn image_regions_track_disjoint_and_overlapping_copies() {
    let disjoint = image_region_capture(false);
    assert!(!unordered_resources(&disjoint, 0).contains(&image()));
    let overlap = image_region_capture(true);
    assert!(unordered_resources(&overlap, 0).contains(&image()));
}

fn sub_tile_capture(second_x: i32) -> Capture {
    let mut capture = base_capture();
    let mut object = capture.objects.get(image()).unwrap().object.clone();
    if let Object::Image(image) = &mut object {
        image.extent = [32, 32, 1];
    }
    capture
        .objects
        .insert(image(), Some(0), "image".to_owned(), object);
    let region = |x: i32| BufferImageCopy {
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image_subresource: SubresourceLayers {
            aspect: 1,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        image_offset: [x, 0, 0],
        image_extent: [8, 8, 1],
    };
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![
            Command::CopyBufferImage {
                buffer: buffer(),
                image: image(),
                layout: 0,
                to_image: true,
                regions: vec![region(0)],
            },
            Command::CopyBufferImage {
                buffer: buffer(),
                image: image(),
                layout: 0,
                to_image: true,
                regions: vec![region(second_x)],
            },
        ],
        Vec::new(),
        Vec::new(),
    );
    capture
}

#[test]
fn image_regions_track_adjacent_copy_subrectangles() {
    let adjacent = sub_tile_capture(8);
    assert!(!unordered_resources(&adjacent, 0).contains(&image()));
    let overlap = sub_tile_capture(4);
    assert!(unordered_resources(&overlap, 0).contains(&image()));
}

#[test]
fn video_decode_and_encode_barriers_use_vulkan_stage_and_access_bits() {
    let destination = id(24);
    let mut capture = base_capture();
    capture.objects.insert(
        destination,
        Some(0),
        "encoded-copy".to_owned(),
        Object::Buffer(Buffer {
            size: 2048,
            usage: 0,
            usage_flags2: false,
            flags: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            device_address_alignment: None,

            memory: MemoryBinding::default(),

            memory_group: None,
            video_profiles: Vec::new(),
        }),
    );
    let blob = StdBlob {
        stride: 8,
        count: 1,
        data: vec![0; 8],
        pointers: Vec::new(),
    };
    let picture = VideoPictureResource {
        coded_offset: [0, 0],
        coded_extent: [16, 16],
        base_array_layer: 0,
        image_view: ObjectId::NONE,
    };
    let barrier = |buffer: ObjectId,
                   source_stage: u64,
                   source_access: u64,
                   destination_stage: u64,
                   destination_access: u64| Command::Barrier {
        dependency_flags: 0,
        memory_barriers: Vec::new(),
        buffer_barriers: vec![BufferBarrier {
            buffer: Some(buffer),
            offset: 0,
            size: 16,
            source_stage,
            source_access,
            source_access_3: 0,
            destination_stage,
            destination_access,
            destination_access_3: 0,
            source_queue_family: u32::MAX,
            destination_queue_family: u32::MAX,
        }],
        image_barriers: Vec::new(),
        tensor_barriers: Vec::new(),
        sync2: true,
    };
    submit(
        &mut capture,
        1,
        0,
        0,
        1,
        vec![
            fill(buffer()),
            barrier(buffer(), 1 << 32, 1 << 12, 0x0400_0000, 0x8_0000_0000),
            Command::DecodeVideo {
                info: VideoDecode {
                    flags: 0,
                    src_buffer: buffer(),
                    src_buffer_offset: 0,
                    src_buffer_range: 16,
                    dst_picture: picture,
                    setup_reference_slot: None,
                    reference_slots: Vec::new(),
                    picture: VideoDecodePicture::H264(VideoDecodeH264Picture {
                        std_picture: blob.clone(),
                        slice_offsets: Vec::new(),
                    }),
                    inline_query: None,
                    inline_parameters: None,
                },
            },
            Command::EncodeVideo {
                info: VideoEncode {
                    flags: 0,
                    dst_buffer: second_buffer(),
                    dst_buffer_offset: 0,
                    dst_buffer_range: 16,
                    src_picture: picture,
                    setup_reference_slot: None,
                    reference_slots: Vec::new(),
                    picture: VideoEncodePicture::H264(VideoEncodeH264Picture {
                        std_picture: blob,
                        generate_prefix_nalu: false,
                        slices: Vec::new(),
                    }),
                    inline_query: None,
                    intra_refresh: None,
                    quantization_map: None,
                    rate_limited_quantization_map: None,
                    downsampled: None,
                    preceding_externally_encoded_bytes: 0,
                },
            },
            barrier(
                second_buffer(),
                0x0800_0000,
                0x40_0000_0000,
                1 << 32,
                1 << 11,
            ),
            copy_buffer(second_buffer(), destination),
        ],
        Vec::new(),
        Vec::new(),
    );
    assert!(unordered_resources(&capture, 0).is_empty());
}
