use lampas_core::{GraphicsApi, ObjectId};
use lampas_frame::capture::FrameOp;
use lampas_frame::{
    Capture, Error, EventKind, Frame, LayoutTransition, ResourceAccess, ResourceSpan,
};
use lampas_image::ClearValue;
use lampas_model::vulkan::{
    AttachmentReference, Buffer, Command, DescriptorBinding, DescriptorBindingContent,
    DescriptorContent, DescriptorCounts, DescriptorKind, DescriptorSet, DescriptorSetLayout,
    Framebuffer, Image, ImageView, MemoryBinding, Object, QueueInfo, Recording, Rect, RenderPass,
    RenderPassAttachment, RenderPassSubpass, SemaphoreSignal, Submission, SubmissionKind,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn buffer() -> ObjectId {
    id(21)
}

fn layout() -> ObjectId {
    id(41)
}

fn set() -> ObjectId {
    id(42)
}

fn build_error(capture: &Capture) -> Error {
    match Frame::build(capture, 0) {
        Ok(_) => panic!("frame build unexpectedly succeeded"),
        Err(error) => error,
    }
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
    capture.objects.insert(
        buffer(),
        Some(0),
        "buffer".to_owned(),
        Object::Buffer(Buffer {
            size: 128,
            usage: 0,
            flags: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            memory: MemoryBinding::default(),
        }),
    );
    capture.objects.insert(
        layout(),
        Some(0),
        "layout".to_owned(),
        Object::DescriptorSetLayout(DescriptorSetLayout {
            flags: 0,
            bindings: vec![DescriptorBinding {
                binding: 0,
                descriptor_type: 8,
                count: 2,
                stages: 0,
                flags: 0,
                immutable_samplers: Vec::new(),
                mutable_types: Vec::new(),
            }],
            descriptor_buffer: None,
        }),
    );
    capture.objects.insert(
        set(),
        Some(0),
        "set".to_owned(),
        Object::DescriptorSet(DescriptorSet {
            layout: layout(),
            counts: DescriptorCounts::default(),
        }),
    );
    capture.descriptor_snapshots.insert(
        (set(), 0),
        vec![
            DescriptorBindingContent {
                binding: 0,
                array_index: 0,
                descriptor_type: DescriptorKind::UniformBufferDynamic,
                content: DescriptorContent::Buffer {
                    buffer: buffer(),
                    offset: 0,
                    size: 16,
                },
            },
            DescriptorBindingContent {
                binding: 0,
                array_index: 1,
                descriptor_type: DescriptorKind::UniformBufferDynamic,
                content: DescriptorContent::Buffer {
                    buffer: buffer(),
                    offset: 0,
                    size: 16,
                },
            },
        ],
    );
    capture
}

fn submit(capture: &mut Capture, commands: Vec<Command>) {
    capture.seed_commands(1, id(101), commands);
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence: 1,
        queue: 0,
        frame_index: 0,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffers: vec![Recording {
            buffer: id(101),
            recording: 1,
        }],
        waits: Vec::<SemaphoreSignal>::new(),
        signals: Vec::<SemaphoreSignal>::new(),
        fence: ObjectId::NONE,
    }));
}

fn bind_dynamic(offsets: Vec<u32>) -> Command {
    Command::BindDescriptorSets {
        bind_point: 0,
        layout: layout(),
        first_set: 0,
        sets: vec![set()],
        dynamic_offsets: offsets,
    }
}

fn draw() -> Command {
    Command::Draw {
        vertex_count: 3,
        instance_count: 1,
        first_vertex: 0,
        first_instance: 0,
    }
}

#[test]
fn frame_build_enforces_buffer_recording_and_dynamic_state_contracts() {
    let mut capture = base_capture();
    submit(
        &mut capture,
        vec![Command::FillBuffer {
            buffer: buffer(),
            offset: 112,
            size: 32,
            data: 0,
        }],
    );
    assert!(matches!(
        build_error(&capture),
        Error::BufferSpanOutOfRange {
            buffer: found,
            offset: 112,
            size: 32,
            capacity: 128,
        } if found == buffer()
    ));

    let mut capture = base_capture();
    submit(
        &mut capture,
        vec![Command::FillBuffer {
            buffer: buffer(),
            offset: 16,
            size: u64::MAX,
            data: 0,
        }],
    );
    assert!(Frame::build(&capture, 0).is_ok());

    let mut capture = base_capture();
    submit(
        &mut capture,
        vec![Command::ExecuteCommands {
            command_buffers: vec![Recording {
                buffer: id(199),
                recording: 99,
            }],
        }],
    );
    assert!(matches!(
        build_error(&capture),
        Error::MissingRecording { recording: 99 }
    ));

    let mut capture = base_capture();
    submit(
        &mut capture,
        vec![Command::ExecuteCommands {
            command_buffers: vec![Recording {
                buffer: id(101),
                recording: 1,
            }],
        }],
    );
    assert!(matches!(
        build_error(&capture),
        Error::RecursiveRecording { recording: 1 }
    ));

    let mut capture = base_capture();
    submit(&mut capture, vec![bind_dynamic(vec![0]), draw()]);
    assert!(matches!(
        build_error(&capture),
        Error::DynamicCountMismatch {
            expected: 2,
            actual: 1
        }
    ));

    let mut capture = base_capture();
    capture.descriptor_snapshots.insert(
        (set(), 0),
        vec![DescriptorBindingContent {
            binding: 0,
            array_index: 2,
            descriptor_type: DescriptorKind::UniformBufferDynamic,
            content: DescriptorContent::Buffer {
                buffer: buffer(),
                offset: 0,
                size: 16,
            },
        }],
    );
    submit(&mut capture, vec![bind_dynamic(vec![0, 16]), draw()]);
    assert!(matches!(
        build_error(&capture),
        Error::DynamicOffsetOutOfRange {
            binding: 0,
            array_index: 2,
            count: 2,
            ..
        }
    ));

    let mut capture = base_capture();
    submit(&mut capture, vec![bind_dynamic(vec![16, 32]), draw()]);
    let frame = Frame::build(&capture, 0).unwrap();
    let draw = frame
        .events
        .iter()
        .find(|event| matches!(event.kind, EventKind::Draw))
        .expect("draw event");
    let offsets: Vec<u64> = draw
        .descriptors(&capture)
        .iter()
        .map(|binding| binding.offset)
        .collect();
    assert_eq!(offsets, vec![16, 32]);
    assert!(draw.edges.iter().any(|edge| {
        edge.resource == buffer()
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 32,
                    size: 16,
                }
    }));
}

#[test]
fn attachment_layout_transitions_and_edges_follow_render_pass_state() {
    let image = id(23);
    let view = id(24);
    let render_pass = id(41);
    let framebuffer = id(42);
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
    capture.objects.insert(
        image,
        Some(0),
        "image".to_owned(),
        Object::Image(Image {
            extent: [16, 16, 1],
            format: 37,
            external_format: None,
            external_properties: None,
            migration_format: None,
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
            initial_layout: 1,
            memory: MemoryBinding::default(),
        }),
    );
    capture.objects.insert(
        view,
        Some(0),
        "view".to_owned(),
        Object::ImageView(ImageView {
            image,
            format: 37,
            view_type: 0,
            aspects: 1,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
            components: [0; 4],
            flags: 0,
            usage: None,
            min_lod: None,
            slice: None,
            ycbcr_conversion: None,
        }),
    );
    capture.objects.insert(
        render_pass,
        Some(0),
        "pass".to_owned(),
        Object::RenderPass(RenderPass {
            flags: 0,
            attachments: vec![RenderPassAttachment {
                flags: 0,
                format: 37,
                samples: 1,
                load_op: 1,
                store_op: 0,
                stencil_load_op: 2,
                stencil_store_op: 1,
                initial_layout: 1,
                final_layout: 3,
                stencil_initial_layout: None,
                stencil_final_layout: None,
            }],
            subpasses: vec![RenderPassSubpass {
                colors: vec![AttachmentReference {
                    attachment: 0,
                    layout: 2,
                    aspect: 1,
                }],
                ..Default::default()
            }],
            dependencies: Vec::new(),
            correlation_masks: Vec::new(),
            density_map: None,
        }),
    );
    capture.objects.insert(
        framebuffer,
        Some(0),
        "framebuffer".to_owned(),
        Object::Framebuffer(Framebuffer {
            flags: 0,
            render_pass,
            attachments: vec![view],
            attachment_images: Vec::new(),
            extent: [16, 16],
            layers: 1,
        }),
    );
    submit(
        &mut capture,
        vec![
            Command::BeginRenderPass {
                framebuffer,
                render_pass,
                render_area: Rect {
                    offset: [0, 0],
                    extent: [16, 16],
                },
                subpass_contents: 0,
                clear_values: vec![ClearValue::ZERO],
                attachments: Vec::new(),
                sample_locations: Vec::new(),
            },
            Command::EndRenderPass,
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let pass = frame
        .events
        .iter()
        .find(|event| event.kind == EventKind::Pass)
        .expect("pass event");
    let attachment = pass
        .attachments
        .iter()
        .find(|attachment| attachment.image == image)
        .expect("pass attachment");
    assert_eq!(attachment.view, view);
    assert_eq!(attachment.layout, 2);
    assert_eq!(attachment.initial_layout, 1);
    assert_eq!(attachment.final_layout, 3);
    assert_eq!(attachment.color_index, Some(0));
    assert!(
        attachment
            .usage
            .contains(lampas_frame::AttachmentUsage::COLOR)
    );
    let transitions: Vec<_> = pass
        .syncs
        .iter()
        .filter(|sync| sync.resource == image)
        .filter_map(|sync| sync.transition)
        .collect();
    assert!(transitions.contains(&LayoutTransition {
        previous: 1,
        next: 2,
    }));
    assert!(transitions.contains(&LayoutTransition {
        previous: 2,
        next: 3,
    }));
    let subpass = frame
        .events
        .iter()
        .find(|event| event.kind == EventKind::Subpass)
        .expect("subpass event");
    assert!(subpass.edges.iter().any(|edge| {
        edge.resource == image
            && matches!(
                edge.access,
                ResourceAccess::Write | ResourceAccess::ReadWrite
            )
            && edge.detail.writes & lampas_frame::access::bits::COLOR_ATTACHMENT_WRITE != 0
    }));
}
