use lampas_core::{GraphicsApi, ObjectId};
use lampas_frame::capture::{FrameOp, ResourceContent};
use lampas_frame::{
    Capture, Error, EventKind, Frame, LayoutTransition, ResourceAccess, ResourceSpan,
};
use lampas_image::ClearValue;
use lampas_model::vulkan::{
    Attachment, AttachmentReference, Buffer, BufferSlice, Command, Completeness, Content,
    ContentSnapshot, ContentStage, DescriptorBinding, DescriptorBindingContent, DescriptorContent,
    DescriptorCounts, DescriptorKind, DescriptorSet, DescriptorSetLayout, Framebuffer, HostEvent,
    HostEventKind, Image, ImageView, MemoryBinding, Object, OpticalFlowSession, QueueInfo,
    Recording, Rect, RenderPass, RenderPassAttachment, RenderPassSubpass, SemaphoreSignal,
    Submission, SubmissionKind,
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
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: id(101),
            recording: 1,
        }],
        waits: Vec::<SemaphoreSignal>::new(),
        signals: Vec::<SemaphoreSignal>::new(),
        fence: ObjectId::NONE,
        counter_pass_index: None,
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

            initial_layout: 1,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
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
            astc_decode: None,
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
            tile_shading: None,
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
                device_group: None,
            },
            Command::EndRenderPass {
                fragment_density_offsets: Vec::new(),
            },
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

#[test]
fn memory_indirect_and_decompression_commands_drive_frame_edges() {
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
    let mut put_buffer = |id: u32, size: u64, address: Option<u64>| {
        capture.objects.insert(
            ObjectId::from_raw(id),
            Some(0),
            format!("buffer-{id}"),
            Object::Buffer(Buffer {
                size,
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
        if let Some(address) = address {
            capture
                .buffer_addresses
                .insert(ObjectId::from_raw(id), address);
        }
    };
    for (id, size, address) in [
        (50, 128, None),
        (51, 256, Some(0x1000)),
        (52, 256, Some(0x2000)),
        (53, 256, Some(0x3000)),
        (54, 256, Some(0x4000)),
        (55, 128, Some(0x5000)),
        (56, 64, Some(0x6000)),
    ] {
        put_buffer(id, size, address);
    }
    let snapshot = |buffer: ObjectId, data: Vec<u8>| {
        let mut content = ResourceContent::default();
        content.insert(ContentSnapshot {
            stage: ContentStage::Start,
            layouts: Vec::new(),
            content: Content::Buffer { buffer, data },
            completeness: Completeness::complete(),
        });
        content
    };
    let mut indirect = vec![0u8; 64];
    indirect[0..8].copy_from_slice(&0x1000u64.to_le_bytes());
    indirect[8..16].copy_from_slice(&0x2000u64.to_le_bytes());
    indirect[16..24].copy_from_slice(&16u64.to_le_bytes());
    indirect[32..40].copy_from_slice(&0x1010u64.to_le_bytes());
    indirect[40..48].copy_from_slice(&0x2080u64.to_le_bytes());
    indirect[48..56].copy_from_slice(&32u64.to_le_bytes());
    capture
        .contents
        .insert((0, id(50)), snapshot(id(50), indirect));
    let mut decompress = vec![0u8; 48];
    decompress[0..8].copy_from_slice(&0x1000u64.to_le_bytes());
    decompress[8..16].copy_from_slice(&0x2000u64.to_le_bytes());
    decompress[16..24].copy_from_slice(&16u64.to_le_bytes());
    decompress[24..32].copy_from_slice(&32u64.to_le_bytes());
    capture
        .contents
        .insert((0, id(55)), snapshot(id(55), decompress));
    capture
        .contents
        .insert((0, id(56)), snapshot(id(56), 1u32.to_le_bytes().to_vec()));
    submit(
        &mut capture,
        vec![
            Command::CopyMemoryIndirect {
                commands: BufferSlice {
                    buffer: id(50),
                    offset: 0,
                },
                copy_count: 2,
                stride: 32,
                source_flags: 1,
                destination_flags: 1,
                range_size: Some(64),
            },
            Command::DecompressMemory {
                regions: vec![lampas_model::vulkan::MemoryDecompressionRegion {
                    source: BufferSlice {
                        buffer: id(53),
                        offset: 0,
                    },
                    destination: BufferSlice {
                        buffer: id(54),
                        offset: 0,
                    },
                    compressed_size: 16,
                    decompressed_size: 32,
                    method: 1,
                }],
            },
            Command::DecompressMemoryIndirect {
                commands: BufferSlice {
                    buffer: id(55),
                    offset: 0,
                },
                count: BufferSlice {
                    buffer: id(56),
                    offset: 0,
                },
                stride: 48,
                method: None,
                max_count: None,
            },
            Command::SetPerformanceMarkerIntel { marker: 0x1234 },
            Command::SetPerformanceOverrideIntel {
                ty: 1,
                enable: true,
                parameter: 9,
            },
            Command::SetPerformanceStreamMarkerIntel { marker: 7 },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let copy = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("CopyMemoryIndirect"))
        .expect("copy memory indirect event");
    assert!(copy.edges.iter().any(|edge| {
        edge.resource == id(51)
            && edge.access == ResourceAccess::Read
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 0,
                    size: 16,
                }
    }));
    assert!(copy.edges.iter().any(|edge| {
        edge.resource == id(52)
            && edge.access == ResourceAccess::Write
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 0,
                    size: 16,
                }
    }));
    assert!(copy.edges.iter().any(|edge| {
        edge.resource == id(52)
            && edge.access == ResourceAccess::Write
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 128,
                    size: 32,
                }
    }));
    assert_eq!(copy.flows.len(), 2);

    let direct = frame
        .events
        .iter()
        .find(|event| event.label == "DecompressMemory(1 regions)")
        .expect("direct decompression event");
    assert!(direct.edges.iter().any(|edge| {
        edge.resource == id(53)
            && edge.access == ResourceAccess::Read
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 0,
                    size: 16,
                }
    }));
    assert!(direct.edges.iter().any(|edge| {
        edge.resource == id(54)
            && edge.access == ResourceAccess::Write
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 0,
                    size: 32,
                }
    }));

    let indirect = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("DecompressMemoryIndirect"))
        .expect("indirect decompression event");
    assert!(indirect.edges.iter().any(|edge| {
        edge.resource == id(51)
            && edge.access == ResourceAccess::Read
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 0,
                    size: 16,
                }
    }));
    assert!(indirect.edges.iter().any(|edge| {
        edge.resource == id(52)
            && edge.access == ResourceAccess::Write
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 0,
                    size: 32,
                }
    }));

    for label in [
        "SetPerformanceMarkerINTEL(0x1234)",
        "SetPerformanceOverrideINTEL(type 1, enable true, parameter 0x9)",
        "SetPerformanceStreamMarkerINTEL(0x7)",
    ] {
        let event = frame
            .events
            .iter()
            .find(|event| event.label == label)
            .unwrap_or_else(|| panic!("missing event {label}"));
        assert_eq!(event.kind, EventKind::Label);
    }
}

#[test]
fn optical_flow_bind_sparse_events_drive_later_frame_edges() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    capture.queues.insert(
        0,
        QueueInfo {
            id: 0,
            device: 0,
            family: 5,
            index: 0,
        },
    );
    let input_image = id(61);
    let input_view = id(62);
    let output_image = id(63);
    let output_view = id(64);
    let session = id(65);
    for (image, view, format) in [
        (input_image, input_view, 44),
        (output_image, output_view, 1_000_464_000),
    ] {
        capture.objects.insert(
            image,
            Some(0),
            "image".to_owned(),
            Object::Image(Image {
                extent: [64, 64, 1],
                format,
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
                optical_flow_usage: Some(1),
                tiling_control: None,
                compression: None,

                initial_layout: 0,
                memory: MemoryBinding::default(),
                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        capture.objects.insert(
            view,
            Some(0),
            "view".to_owned(),
            Object::ImageView(ImageView {
                image,
                format,
                view_type: 1,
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
                astc_decode: None,
            }),
        );
    }
    capture.objects.insert(
        session,
        Some(0),
        "session".to_owned(),
        Object::OpticalFlowSession(OpticalFlowSession {
            width: 64,
            height: 64,
            image_format: 44,
            flow_vector_format: 1_000_464_000,
            cost_format: 0,
            output_grid_size: 4,
            hint_grid_size: 0,
            performance_level: 1,
            flags: 0,
        }),
    );
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 1,
        frame_index: 0,
        kind: HostEventKind::OpticalFlowBind {
            session,
            binding: 1,
            view: input_view,
            layout: 1,
        },
    }));
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 2,
        frame_index: 0,
        kind: HostEventKind::OpticalFlowBind {
            session,
            binding: 4,
            view: output_view,
            layout: 1,
        },
    }));
    let region = Rect {
        offset: [4, 8],
        extent: [16, 16],
    };
    capture.seed_commands(
        1,
        id(101),
        vec![Command::OpticalFlowExecute {
            session,
            flags: 0,
            regions: vec![region],
        }],
    );
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence: 3,
        queue: 0,
        frame_index: 1,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: id(101),
            recording: 1,
        }],
        waits: Vec::<SemaphoreSignal>::new(),
        signals: Vec::<SemaphoreSignal>::new(),
        fence: ObjectId::NONE,
        counter_pass_index: None,
    }));
    let frame = Frame::build(&capture, 1).unwrap();
    let event = frame
        .events
        .iter()
        .find(|event| event.optical_flow_regions.is_some())
        .expect("optical flow event");
    assert_eq!(event.kind, EventKind::Dispatch);
    assert_eq!(event.optical_flow_regions, Some(vec![region]));
    let input = event
        .edges
        .iter()
        .find(|edge| edge.resource == input_image)
        .expect("input edge");
    assert_eq!(input.access, ResourceAccess::Read);
    assert_eq!(
        input.detail.reads,
        lampas_frame::access::bits::OPTICAL_FLOW_READ
    );
    assert_eq!(
        input.detail.stage,
        lampas_frame::access::stage::OPTICAL_FLOW
    );
    let output = event
        .edges
        .iter()
        .find(|edge| edge.resource == output_image)
        .expect("output edge");
    assert_eq!(output.access, ResourceAccess::Write);
    assert_eq!(
        output.detail.writes,
        lampas_frame::access::bits::OPTICAL_FLOW_WRITE
    );
    assert_eq!(
        output.detail.stage,
        lampas_frame::access::stage::OPTICAL_FLOW
    );
    assert!(
        frame
            .events
            .iter()
            .all(|event| !event.label.contains("binding point"))
    );
}

#[test]
fn vendor_commands_bind_subpass_shading_cluster_draws_and_invocation_mask() {
    let mut capture = base_capture();
    let image = id(70);
    let view = id(71);
    let pipeline = id(72);
    let memory = id(73);
    capture.objects.insert(
        image,
        Some(0),
        "mask image".to_owned(),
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
            usage: 0x0004_0000,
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
        view,
        Some(0),
        "mask view".to_owned(),
        Object::ImageView(ImageView {
            image,
            format: 37,
            view_type: 1,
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
            astc_decode: None,
        }),
    );
    capture.objects.insert(
        pipeline,
        Some(0),
        "subpass pipeline".to_owned(),
        Object::ComputePipeline(lampas_model::vulkan::ComputePipeline {
            layout: ObjectId::NONE,
            stage: lampas_model::vulkan::PipelineStage {
                stage: 0x4000,
                module: ObjectId::NONE,
                entry_point: "main".to_owned(),
                specialization: Default::default(),
                mappings: Vec::new(),
                node: None,
            },
            flags: 0,
            flags2: 0,
            indirect: None,
            subpass_shading: Some(lampas_model::vulkan::SubpassShadingPipeline {
                render_pass: ObjectId::NONE,
                subpass: 0,
            }),
            binaries: Vec::new(),
        }),
    );
    capture.objects.insert(
        memory,
        Some(0),
        "tile memory".to_owned(),
        Object::Memory(lampas_model::vulkan::Memory {
            allocation_size: 4096,
            memory_type_index: 0,
            dedicated: None,
            external: None,
            device_address_alignment: None,
            allocation_flags: 0,
            device_mask: 0,
        }),
    );
    submit(
        &mut capture,
        vec![
            Command::BindInvocationMask { view, layout: 1 },
            Command::BindPipeline {
                bind_point: 1_000_369_003,
                pipeline,
            },
            Command::SubpassShading,
            Command::BindPipeline {
                bind_point: 0,
                pipeline,
            },
            Command::DrawCluster {
                group_count: [2, 3, 4],
            },
            Command::DrawClusterIndirect {
                buffer: buffer(),
                offset: 8,
            },
            Command::TraceRays {
                raygen: Default::default(),
                miss: Default::default(),
                hit: Default::default(),
                callable: Default::default(),
                width: 4,
                height: 4,
                depth: 1,
            },
            Command::BindInvocationMask {
                view: ObjectId::NONE,
                layout: 0,
            },
            Command::Draw {
                vertex_count: 3,
                instance_count: 1,
                first_vertex: 0,
                first_instance: 0,
            },
            Command::BindTileMemory {
                memory: Some(memory),
            },
            Command::BeginPerTileExecution,
            Command::DispatchTile,
            Command::EndPerTileExecution,
            Command::SetCheckpoint { marker: 0x1234 },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let subpass = frame
        .events
        .iter()
        .find(|event| event.label == "SubpassShadingHUAWEI")
        .expect("subpass shading event");
    assert_eq!(subpass.kind, EventKind::Dispatch);
    assert_eq!(subpass.bind_point, 1_000_369_003);
    assert_eq!(subpass.pipeline, Some(pipeline));
    let cluster = frame
        .events
        .iter()
        .find(|event| event.label == "DrawClusterHUAWEI(2 x 3 x 4)")
        .expect("cluster draw event");
    assert_eq!(cluster.kind, EventKind::Draw);
    assert_eq!(
        cluster.draw,
        Some(lampas_frame::DrawCall::Cluster {
            group_count: [2, 3, 4]
        })
    );
    assert!(cluster.edges.iter().all(|edge| edge.resource != image));
    let trace = frame
        .events
        .iter()
        .find(|event| event.label == "TraceRays(4 x 4 x 1)")
        .expect("ray tracing dispatch event");
    let mask = trace
        .edges
        .iter()
        .find(|edge| edge.resource == image)
        .expect("trace rays reads invocation mask");
    assert_eq!(mask.access, ResourceAccess::Read);
    assert_eq!(
        mask.detail.stage,
        lampas_frame::access::stage::INVOCATION_MASK
    );
    assert_eq!(
        mask.detail.reads,
        lampas_frame::access::bits::INVOCATION_MASK_READ
    );
    let indirect = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("DrawClusterIndirectHUAWEI"))
        .expect("cluster indirect event");
    assert_eq!(
        indirect.draw,
        Some(lampas_frame::DrawCall::ClusterIndirect {
            buffer: buffer(),
            offset: 8
        })
    );
    assert!(
        indirect
            .edges
            .iter()
            .any(|edge| { edge.resource == buffer() && edge.access == ResourceAccess::Read })
    );
    let draw = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("Draw("))
        .expect("regular draw event");
    assert!(draw.edges.iter().all(|edge| edge.resource != image));
    let tile = frame
        .events
        .iter()
        .find(|event| event.label == "DispatchTileQCOM")
        .expect("dispatch tile event");
    assert_eq!(tile.kind, EventKind::Dispatch);
    assert_eq!(tile.bind_point, 1);
    assert!(frame.events.iter().any(|event| {
        event.label.contains("BindTileMemoryQCOM") && event.kind == EventKind::Bind
    }));
    assert!(frame.events.iter().any(|event| {
        event.label == "SetCheckpointNV(0x1234)" && event.kind == EventKind::Marker
    }));
    assert!(
        frame
            .events
            .iter()
            .any(|event| event.label == "BeginPerTileExecutionQCOM")
    );
    assert!(
        frame
            .events
            .iter()
            .any(|event| event.label == "EndPerTileExecutionQCOM")
    );
}

#[test]
fn tensor_copy_barriers_and_descriptors_drive_frame_edges_and_syncs() {
    use lampas_model::vulkan::{EventDependency, Tensor, TensorBarrier, TensorCopy, TensorView};
    let mut capture = base_capture();
    let source = id(60);
    let destination = id(61);
    let view = id(62);
    let tensor_layout = id(70);
    let tensor_set = id(71);
    let event = id(95);
    let tensor = Tensor {
        flags: 0,
        tiling: 1,
        format: 106,
        dimensions: vec![4, 8, 16],
        strides: vec![128, 16, 1],
        usage: 0x7,
        sharing_mode: 0,
        queue_families: Vec::new(),
        external_handle_types: 0,
        memory: MemoryBinding::default(),
    };
    for (object, name) in [
        (source, "tensor-source"),
        (destination, "tensor-destination"),
    ] {
        capture.objects.insert(
            object,
            Some(0),
            name.to_owned(),
            Object::Tensor(tensor.clone()),
        );
    }
    capture.objects.insert(
        view,
        Some(0),
        "tensor-view".to_owned(),
        Object::TensorView(TensorView {
            tensor: source,
            format: 106,
            flags: 0,
        }),
    );
    capture.objects.insert(
        event,
        Some(0),
        "event".to_owned(),
        Object::Event(lampas_model::vulkan::EventObject { flags: 0 }),
    );
    capture.objects.insert(
        tensor_layout,
        Some(0),
        "tensor-layout".to_owned(),
        Object::DescriptorSetLayout(DescriptorSetLayout {
            flags: 0,
            bindings: vec![DescriptorBinding {
                binding: 0,
                descriptor_type: 1_000_460_000,
                count: 1,
                stages: 0x10,
                flags: 0,
                immutable_samplers: Vec::new(),
                mutable_types: Vec::new(),
            }],
            descriptor_buffer: None,
        }),
    );
    capture.objects.insert(
        tensor_set,
        Some(0),
        "tensor-set".to_owned(),
        Object::DescriptorSet(DescriptorSet {
            layout: tensor_layout,
            counts: DescriptorCounts::of(&[(0, 1)]),
        }),
    );
    capture.descriptor_snapshots.insert(
        (tensor_set, 0),
        vec![DescriptorBindingContent {
            binding: 0,
            array_index: 0,
            descriptor_type: DescriptorKind::Tensor,
            content: DescriptorContent::Tensor { view },
        }],
    );
    let barrier = TensorBarrier {
        tensor: Some(source),
        source_stage: 0x10,
        source_access: 0x20,
        destination_stage: 0x40,
        destination_access: 0x80,
        source_queue_family: 0,
        destination_queue_family: 0,
    };
    submit(
        &mut capture,
        vec![
            Command::CopyTensor {
                source,
                destination,
                regions: vec![TensorCopy {
                    source_offset: vec![0, 0, 0],
                    destination_offset: vec![0, 0, 0],
                    extent: vec![4, 8, 16],
                }],
            },
            Command::Barrier {
                dependency_flags: 0,
                memory_barriers: Vec::new(),
                buffer_barriers: Vec::new(),
                image_barriers: Vec::new(),
                tensor_barriers: vec![barrier],
                sync2: true,
            },
            Command::BindDescriptorSets {
                bind_point: 0,
                layout: tensor_layout,
                first_set: 0,
                sets: vec![tensor_set],
                dynamic_offsets: Vec::new(),
            },
            draw(),
            Command::WaitEvents {
                events: vec![event],
                dependencies: vec![EventDependency {
                    dependency_flags: 0,
                    source_stage: 0,
                    destination_stage: 0,
                    memory_barriers: Vec::new(),
                    buffer_barriers: Vec::new(),
                    image_barriers: Vec::new(),
                    tensor_barriers: vec![barrier],
                }],
                sync2: true,
            },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let copy = frame
        .events
        .iter()
        .find(|event| event.kind == EventKind::Copy)
        .expect("tensor copy event");
    assert!(copy.edges.iter().any(|edge| {
        edge.resource == source
            && edge.access == ResourceAccess::Read
            && edge.span == ResourceSpan::Whole
    }));
    assert!(copy.edges.iter().any(|edge| {
        edge.resource == destination
            && edge.access == ResourceAccess::Write
            && edge.span == ResourceSpan::Whole
    }));
    let barrier_event = frame
        .events
        .iter()
        .find(|event| {
            event
                .label
                .starts_with("PipelineBarrier(0 buffers, 0 images, 0 memory, 1 tensors)")
        })
        .expect("tensor barrier event");
    let sync = barrier_event
        .syncs
        .iter()
        .find(|sync| sync.resource == source)
        .expect("tensor barrier sync");
    assert_eq!(sync.span, ResourceSpan::Whole);
    assert_eq!(sync.masks.source_stage, 0x10);
    assert_eq!(sync.masks.source_access, 0x20);
    assert_eq!(sync.masks.destination_stage, 0x40);
    assert_eq!(sync.masks.destination_access, 0x80);
    let draw_event = frame
        .events
        .iter()
        .find(|event| event.kind == EventKind::Draw)
        .expect("draw event");
    assert!(
        draw_event
            .edges
            .iter()
            .any(|edge| { edge.resource == source && edge.access == ResourceAccess::ReadWrite })
    );
    let wait = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("WaitEvents(1 events"))
        .expect("wait events");
    assert!(wait.label.contains("1 tensors"));
    assert!(wait.syncs.iter().any(|sync| sync.resource == source));
}

#[test]
fn cuda_and_cu_kernel_launches_record_read_write_buffer_edges() {
    use lampas_model::vulkan::{CuFunction, CuModule, CudaFunction, CudaModule};
    let mut capture = base_capture();
    capture.objects.insert(
        id(90),
        Some(0),
        "cuda module".to_owned(),
        Object::CudaModule(CudaModule {
            code: b".entry write_value(.param .u64 out_ptr, .param .u32 value) { ret; }".to_vec(),
        }),
    );
    capture.objects.insert(
        id(91),
        Some(0),
        "cuda function".to_owned(),
        Object::CudaFunction(CudaFunction {
            module: id(90),
            name: "write_value".to_owned(),
        }),
    );
    capture.objects.insert(
        id(92),
        Some(0),
        "cu module".to_owned(),
        Object::CuModule(CuModule {
            code: vec![0x7f, b'E', b'L', b'F'],
            use64bit_texturing: None,
        }),
    );
    capture.objects.insert(
        id(93),
        Some(0),
        "cu function".to_owned(),
        Object::CuFunction(CuFunction {
            module: id(92),
            name: "kernel".to_owned(),
        }),
    );
    let params = vec![
        0x1234u64.to_le_bytes().to_vec(),
        7u32.to_le_bytes().to_vec(),
    ];
    submit(
        &mut capture,
        vec![
            Command::CudaLaunchKernel {
                function: id(91),
                grid: [2, 1, 1],
                block: [32, 4, 1],
                shared_mem_bytes: 1024,
                params: params.clone(),
                extras: None,
                resources: vec![buffer()],
            },
            Command::CuLaunchKernel {
                function: id(93),
                grid: [1, 1, 1],
                block: [1, 1, 1],
                shared_mem_bytes: 0,
                params,
                extras: None,
                resources: vec![buffer()],
            },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    for label in [
        "CudaLaunchKernel(2 x 1 x 1, block 32 x 4 x 1, 2 params, 1 buffers)",
        "CuLaunchKernel(1 x 1 x 1, block 1 x 1 x 1, 2 params, 1 buffers)",
    ] {
        let event = frame
            .events
            .iter()
            .find(|event| event.label == label)
            .expect("CUDA launch event");
        assert_eq!(event.kind, EventKind::Dispatch);
        let edge = event
            .edges
            .iter()
            .find(|edge| edge.resource == buffer())
            .expect("CUDA launch buffer edge");
        assert_eq!(edge.access, ResourceAccess::ReadWrite);
        assert_eq!(edge.span, ResourceSpan::Whole);
        assert_eq!(
            edge.detail.stage,
            lampas_frame::access::stage::COMPUTE_SHADER
        );
    }
}

#[test]
fn cluster_and_partitioned_acceleration_builds_use_resolved_layout_edges() {
    use lampas_model::vulkan::{
        AddressPatch, ClusterBuild, ClusterInput, ExecutionLayout, PartitionedBuild, ResourceRange,
        SbtRegion,
    };
    let mut capture = base_capture();
    let scratch = id(80);
    let destination = id(81);
    for (object, name) in [(scratch, "scratch"), (destination, "destination")] {
        capture.objects.insert(
            object,
            Some(0),
            name.to_owned(),
            Object::Buffer(Buffer {
                size: 4096,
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
    capture.indirect_acceleration_layouts.insert(
        (1, 0),
        ExecutionLayout {
            ranges: vec![
                ResourceRange::read(buffer(), 16, 64),
                ResourceRange::write(scratch, 0, 4096),
                ResourceRange::write(destination, 256, 1024),
            ],
            patches: vec![AddressPatch {
                buffer: buffer(),
                offset: 32,
            }],
        },
    );
    capture.indirect_acceleration_layouts.insert(
        (1, 1),
        ExecutionLayout {
            ranges: vec![
                ResourceRange::read(buffer(), 0, 128),
                ResourceRange::write(destination, 0, 2048),
                ResourceRange::write(scratch, 0, 4096),
            ],
            patches: Vec::new(),
        },
    );
    let empty = SbtRegion::default();
    submit(
        &mut capture,
        vec![
            Command::BuildClusterAccelerationStructure {
                build: ClusterBuild {
                    max_acceleration_structure_count: 1,
                    flags: 0,
                    op_type: 0,
                    op_mode: 0,
                    input: ClusterInput::MoveObjects {
                        kind: 1,
                        no_move_overlap: true,
                        max_moved_bytes: 1024,
                    },
                    dst_implicit: None,
                    scratch: BufferSlice {
                        buffer: scratch,
                        offset: 0,
                    },
                    dst_addresses: empty,
                    dst_sizes: empty,
                    src_infos: empty,
                    src_infos_count: None,
                    address_resolution_flags: 0,
                },
            },
            Command::BuildPartitionedAccelerationStructures {
                build: PartitionedBuild {
                    flags: 0,
                    instance_count: 2,
                    max_instance_per_partition_count: 1,
                    partition_count: 1,
                    max_instance_in_global_partition_count: 0,
                    enable_partition_translation: false,
                    source: None,
                    destination: BufferSlice {
                        buffer: destination,
                        offset: 0,
                    },
                    scratch: BufferSlice {
                        buffer: scratch,
                        offset: 0,
                    },
                    src_infos: BufferSlice {
                        buffer: buffer(),
                        offset: 0,
                    },
                    src_infos_count: BufferSlice {
                        buffer: buffer(),
                        offset: 0,
                    },
                },
            },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let cluster = frame
        .events
        .iter()
        .find(|event| {
            event.label == "BuildClusterAccelerationStructure(move objects, implicit destinations)"
        })
        .expect("cluster acceleration build event");
    assert_eq!(cluster.kind, EventKind::Copy);
    let read = cluster
        .edges
        .iter()
        .find(|edge| edge.resource == buffer())
        .expect("cluster input read edge");
    assert_eq!(read.access, ResourceAccess::Read);
    assert_eq!(
        read.span,
        ResourceSpan::Bytes {
            offset: 16,
            size: 64
        }
    );
    assert_eq!(
        read.detail.stage,
        lampas_frame::access::stage::ACCELERATION_STRUCTURE_BUILD
    );
    let write = cluster
        .edges
        .iter()
        .find(|edge| edge.resource == destination)
        .expect("cluster destination write edge");
    assert_eq!(write.access, ResourceAccess::Write);
    assert_eq!(
        write.span,
        ResourceSpan::Bytes {
            offset: 256,
            size: 1024
        }
    );
    let partition = frame
        .events
        .iter()
        .find(|event| {
            event.label == "BuildPartitionedAccelerationStructures(2 instances, 1 partitions)"
        })
        .expect("partitioned acceleration build event");
    assert_eq!(partition.kind, EventKind::Copy);
    assert!(partition.edges.iter().any(|edge| {
        edge.resource == destination
            && edge.access == ResourceAccess::Write
            && edge.span
                == ResourceSpan::Bytes {
                    offset: 0,
                    size: 2048,
                }
    }));
    assert!(
        partition
            .edges
            .iter()
            .any(|edge| { edge.resource == buffer() && edge.access == ResourceAccess::Read })
    );
}

#[test]
fn data_graph_dispatch_uses_data_graph_pipeline_and_tensor_edges() {
    use lampas_model::vulkan::{
        DataGraphPipeline, DataGraphPipelineSession, DataGraphPipelineSource, DataGraphResource,
        PipelineLayout, Shader, Specialization, Tensor, TensorView,
    };
    let mut capture = base_capture();
    let tensor = id(60);
    let view = id(61);
    let tensor_layout = id(70);
    let tensor_set = id(71);
    let pipeline_id = id(72);
    let pipeline_layout_id = id(73);
    let module_id = id(74);
    let session_id = id(75);
    capture.objects.insert(
        tensor,
        Some(0),
        "graph-tensor".to_owned(),
        Object::Tensor(Tensor {
            flags: 0,
            tiling: 1,
            format: 106,
            dimensions: vec![4, 8, 16],
            strides: Vec::new(),
            usage: 0x20,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            memory: MemoryBinding::default(),
        }),
    );
    capture.objects.insert(
        view,
        Some(0),
        "graph-view".to_owned(),
        Object::TensorView(TensorView {
            tensor,
            format: 106,
            flags: 0,
        }),
    );
    capture.objects.insert(
        module_id,
        Some(0),
        "graph-module".to_owned(),
        Object::Shader(Shader { code: Vec::new() }),
    );
    capture.objects.insert(
        tensor_layout,
        Some(0),
        "tensor-layout".to_owned(),
        Object::DescriptorSetLayout(DescriptorSetLayout {
            flags: 0,
            bindings: vec![DescriptorBinding {
                binding: 0,
                descriptor_type: 1_000_460_000,
                count: 1,
                stages: 0x7fff_ffff,
                flags: 0,
                immutable_samplers: Vec::new(),
                mutable_types: Vec::new(),
            }],
            descriptor_buffer: None,
        }),
    );
    capture.objects.insert(
        tensor_set,
        Some(0),
        "tensor-set".to_owned(),
        Object::DescriptorSet(DescriptorSet {
            layout: tensor_layout,
            counts: DescriptorCounts::of(&[(0, 1)]),
        }),
    );
    capture.objects.insert(
        pipeline_layout_id,
        Some(0),
        "graph-layout".to_owned(),
        Object::PipelineLayout(PipelineLayout {
            flags: 0,
            set_layouts: vec![tensor_layout],
            push_constants: Vec::new(),
        }),
    );
    capture.objects.insert(
        pipeline_id,
        Some(0),
        "graph-pipeline".to_owned(),
        Object::DataGraphPipeline(Box::new(DataGraphPipeline {
            flags: 0,
            layout: pipeline_layout_id,
            resources: vec![DataGraphResource {
                descriptor_set: 0,
                binding: 0,
                array_element: 0,
                image_layout: None,
                tensor: None,
            }],
            source: DataGraphPipelineSource::Shader(lampas_model::vulkan::DataGraphShader {
                module: module_id,
                entry_point: "graph".to_owned(),
                specialization: Specialization::default(),
                constants: Vec::new(),
            }),
            compiler_options: None,
            engines: None,
            neural_statistics: None,
            identifier: None,
        })),
    );
    capture.objects.insert(
        session_id,
        Some(0),
        "graph-session".to_owned(),
        Object::DataGraphPipelineSession(DataGraphPipelineSession {
            flags: 0,
            pipeline: pipeline_id,
            bindings: Vec::new(),
            neural_statistics: None,
        }),
    );
    capture.descriptor_snapshots.insert(
        (tensor_set, 0),
        vec![DescriptorBindingContent {
            binding: 0,
            array_index: 0,
            descriptor_type: DescriptorKind::Tensor,
            content: DescriptorContent::Tensor { view },
        }],
    );
    submit(
        &mut capture,
        vec![
            Command::BindPipeline {
                bind_point: 1_000_507_000,
                pipeline: pipeline_id,
            },
            Command::BindDescriptorSets {
                bind_point: 1_000_507_000,
                layout: pipeline_layout_id,
                first_set: 0,
                sets: vec![tensor_set],
                dynamic_offsets: Vec::new(),
            },
            Command::DataGraphDispatch {
                session: session_id,
                flags: 0x1,
                optical_flow: None,
            },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let dispatch = frame
        .events
        .iter()
        .find(|event| event.kind == EventKind::Dispatch)
        .expect("data graph dispatch event");
    assert_eq!(
        dispatch.label,
        "DataGraphDispatch(graph-session, flags 0x1)"
    );
    assert_eq!(dispatch.bind_point, 1_000_507_000);
    assert_eq!(dispatch.pipeline, Some(pipeline_id));
    let edge = dispatch
        .edges
        .iter()
        .find(|edge| edge.resource == tensor)
        .expect("data graph tensor edge");
    assert_eq!(edge.access, ResourceAccess::ReadWrite);
    assert_eq!(
        edge.detail.stage,
        lampas_frame::access::stage::COMPUTE_SHADER
    );
}

#[test]
fn single_node_data_graph_optical_flow_dispatch_uses_bound_pipeline() {
    use lampas_model::vulkan::{
        DataGraphNodeConnection, DataGraphOpticalFlow, DataGraphOpticalFlowDispatch,
        DataGraphPipeline, DataGraphPipelineSession, DataGraphPipelineSource, DataGraphSingleNode,
        PipelineLayout,
    };
    let mut capture = base_capture();
    let layout = id(70);
    let pipeline = id(72);
    let session = id(75);
    capture.objects.insert(
        layout,
        Some(0),
        "graph-layout".to_owned(),
        Object::PipelineLayout(PipelineLayout {
            flags: 0,
            set_layouts: Vec::new(),
            push_constants: Vec::new(),
        }),
    );
    capture.objects.insert(
        pipeline,
        Some(0),
        "optical-flow-pipeline".to_owned(),
        Object::DataGraphPipeline(Box::new(DataGraphPipeline {
            flags: 0,
            layout,
            resources: Vec::new(),
            source: DataGraphPipelineSource::SingleNode(DataGraphSingleNode {
                node_type: lampas_model::vulkan::data_graph::DATA_GRAPH_PIPELINE_NODE_TYPE_OPTICAL_FLOW_ARM
                    as u32,
                connections: vec![DataGraphNodeConnection {
                    set: 0,
                    binding: 0,
                    connection: lampas_model::vulkan::data_graph::DATA_GRAPH_PIPELINE_SESSION_BIND_POINT_OPTICAL_FLOW_CACHE_ARM
                        as u32,
                }],
                optical_flow: Some(DataGraphOpticalFlow {
                    width: 640,
                    height: 480,
                    image_format: 37,
                    flow_vector_format: 100,
                    cost_format: 0,
                    output_grid_size: 4,
                    hint_grid_size: 0,
                    performance_level: 2,
                    flags: 1,
                }),
            }),
            compiler_options: None,
            engines: None,
            neural_statistics: Some(true),
            identifier: Some(vec![1, 2, 3]),
        })),
    );
    capture.objects.insert(
        session,
        Some(0),
        "optical-flow-session".to_owned(),
        Object::DataGraphPipelineSession(DataGraphPipelineSession {
            flags: lampas_model::vulkan::data_graph::DATA_GRAPH_PIPELINE_SESSION_CREATE_OPTICAL_FLOW_CACHE_BIT_ARM,
            pipeline,
            bindings: Vec::new(),
            neural_statistics: Some(1),
        }),
    );
    submit(
        &mut capture,
        vec![
            Command::BindPipeline {
                bind_point: lampas_model::vulkan::data_graph::PIPELINE_BIND_POINT_DATA_GRAPH_ARM,
                pipeline,
            },
            Command::DataGraphDispatch {
                session,
                flags: 0x1,
                optical_flow: Some(DataGraphOpticalFlowDispatch {
                    flags: 0x8,
                    mean_flow_l1_norm_hint: 12,
                }),
            },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let dispatch = frame
        .events
        .iter()
        .find(|event| event.kind == EventKind::Dispatch)
        .expect("data graph dispatch event");
    assert_eq!(
        dispatch.label,
        "DataGraphDispatch(optical-flow-session, flags 0x1, optical flow flags 0x8 hint 12)"
    );
    assert_eq!(
        dispatch.bind_point,
        lampas_model::vulkan::data_graph::PIPELINE_BIND_POINT_DATA_GRAPH_ARM
    );
    assert_eq!(dispatch.pipeline, Some(pipeline));
}

#[test]
fn execution_graph_binds_dispatches_and_records_scratch_and_indirect_edges() {
    use lampas_model::vulkan::{
        Buffer, ExecutionGraphPipeline, GraphDispatchInfo, PipelineLayout, PipelineStage, Shader,
        Specialization,
    };
    const EXECUTION_GRAPH_BIND_POINT: u32 = 1_000_134_000;
    let mut capture = base_capture();
    let pipeline_layout = id(70);
    let pipeline = id(71);
    let scratch = id(72);
    let infos_buffer = id(73);
    let count_info_buffer = id(74);
    let shader = id(75);
    capture.objects.insert(
        pipeline_layout,
        Some(0),
        "graph-layout".to_owned(),
        Object::PipelineLayout(PipelineLayout {
            flags: 0,
            set_layouts: vec![layout()],
            push_constants: Vec::new(),
        }),
    );
    capture.objects.insert(
        shader,
        Some(0),
        "graph-shader".to_owned(),
        Object::Shader(Shader { code: Vec::new() }),
    );
    capture.objects.insert(
        pipeline,
        Some(0),
        "execution-graph".to_owned(),
        Object::ExecutionGraphPipeline(Box::new(ExecutionGraphPipeline {
            layout: pipeline_layout,
            stages: vec![PipelineStage {
                stage: 0x20,
                module: shader,
                entry_point: "main".to_owned(),
                specialization: Specialization::default(),
                mappings: Vec::new(),
                node: None,
            }],
            libraries: Vec::new(),
            base_pipeline: None,
            flags: 0,
            flags2: 0,
            nodes: vec![lampas_model::vulkan::ExecutionGraphNode {
                node_index: 7,
                name: "root".to_owned(),
                index: 0,
            }],
        })),
    );
    for (id_value, name, size) in [
        (scratch, "scratch", 512u64),
        (infos_buffer, "infos", 256),
        (count_info_buffer, "count-info", 128),
    ] {
        capture.objects.insert(
            id_value,
            Some(0),
            name.to_owned(),
            Object::Buffer(Buffer {
                size,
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
    submit(
        &mut capture,
        vec![
            Command::BindPipeline {
                bind_point: EXECUTION_GRAPH_BIND_POINT,
                pipeline,
            },
            Command::BindDescriptorSets {
                bind_point: EXECUTION_GRAPH_BIND_POINT,
                layout: pipeline_layout,
                first_set: 0,
                sets: vec![set()],
                dynamic_offsets: vec![16, 32],
            },
            Command::InitializeGraphScratchMemory {
                pipeline,
                scratch: BufferSlice {
                    buffer: scratch,
                    offset: 64,
                },
                scratch_size: 128,
            },
            Command::DispatchGraph {
                scratch: BufferSlice {
                    buffer: scratch,
                    offset: 0,
                },
                scratch_size: 128,
                infos: vec![GraphDispatchInfo {
                    node_index: 7,
                    payload_stride: 8,
                    payloads: vec![vec![1, 2, 3, 4, 5, 6, 7, 8]],
                }],
            },
            Command::DispatchGraphIndirect {
                scratch: BufferSlice {
                    buffer: scratch,
                    offset: 0,
                },
                scratch_size: 128,
                count: 2,
                infos: BufferSlice {
                    buffer: infos_buffer,
                    offset: 32,
                },
                stride: 32,
            },
            Command::DispatchGraphIndirectCount {
                scratch: BufferSlice {
                    buffer: scratch,
                    offset: 0,
                },
                scratch_size: 128,
                count_info: BufferSlice {
                    buffer: count_info_buffer,
                    offset: 16,
                },
            },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let initialize = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("InitializeGraphScratchMemory"))
        .expect("initialize scratch event");
    assert_eq!(initialize.kind, EventKind::Copy);
    let edge = initialize
        .edges
        .iter()
        .find(|edge| edge.resource == scratch)
        .expect("scratch edge");
    assert_eq!(edge.access, ResourceAccess::ReadWrite);
    assert_eq!(
        edge.detail.stage,
        lampas_frame::access::stage::COMPUTE_SHADER
    );
    assert_eq!(
        edge.detail.reads,
        lampas_frame::access::bits::SHADER_STORAGE_READ
    );
    assert_eq!(
        edge.detail.writes,
        lampas_frame::access::bits::SHADER_STORAGE_WRITE
    );
    assert_eq!(
        initialize
            .edges
            .iter()
            .filter(|edge| edge.resource == buffer())
            .count(),
        0
    );

    let dispatch = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("DispatchGraph("))
        .expect("host dispatch event");
    assert_eq!(dispatch.kind, EventKind::Dispatch);
    assert_eq!(dispatch.bind_point, EXECUTION_GRAPH_BIND_POINT);
    assert_eq!(dispatch.pipeline, Some(pipeline));
    assert!(
        dispatch
            .edges
            .iter()
            .any(|edge| { edge.resource == scratch && edge.access == ResourceAccess::ReadWrite })
    );
    let descriptor_edge = dispatch
        .edges
        .iter()
        .find(|edge| edge.resource == buffer())
        .expect("execution graph descriptor edge");
    assert_eq!(descriptor_edge.access, ResourceAccess::Read);
    assert_eq!(
        descriptor_edge.detail.stage,
        lampas_frame::access::stage::COMPUTE_SHADER
    );

    let indirect = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("DispatchGraphIndirect("))
        .expect("indirect dispatch event");
    assert_eq!(indirect.bind_point, EXECUTION_GRAPH_BIND_POINT);
    assert_eq!(indirect.pipeline, Some(pipeline));
    assert!(
        indirect
            .edges
            .iter()
            .any(|edge| { edge.resource == infos_buffer && edge.access == ResourceAccess::Read })
    );

    let indirect_count = frame
        .events
        .iter()
        .find(|event| event.label.starts_with("DispatchGraphIndirectCount("))
        .expect("indirect count dispatch event");
    assert_eq!(indirect_count.bind_point, EXECUTION_GRAPH_BIND_POINT);
    assert_eq!(indirect_count.pipeline, Some(pipeline));
    assert!(
        indirect_count.edges.iter().any(|edge| {
            edge.resource == count_info_buffer && edge.access == ResourceAccess::Read
        })
    );
}

#[test]
fn gpa_session_commands_and_host_events_become_query_events() {
    use lampas_model::vulkan::gpa::{
        GpaClockModeInfo, GpaDeviceClockInfo, GpaPerfCounter, GpaSampleBeginInfo, GpaSession,
    };
    let mut capture = base_capture();
    let session = id(70);
    let clone = id(71);
    capture.objects.insert(
        session,
        Some(0),
        "gpa".to_owned(),
        Object::GpaSession(GpaSession {
            secondary_copy_source: None,
        }),
    );
    capture.objects.insert(
        clone,
        Some(0),
        "gpaClone".to_owned(),
        Object::GpaSession(GpaSession {
            secondary_copy_source: Some(session),
        }),
    );
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 1,
        frame_index: 0,
        kind: HostEventKind::GpaClockMode {
            device: 0,
            info: GpaClockModeInfo {
                clock_mode: 2,
                memory_clock_ratio_to_peak: 0.5,
                engine_clock_ratio_to_peak: 0.75,
            },
        },
    }));
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 2,
        frame_index: 0,
        kind: HostEventKind::GpaDeviceClockInfo {
            device: 0,
            info: GpaDeviceClockInfo {
                memory_clock_ratio_to_peak: 0.5,
                engine_clock_ratio_to_peak: 0.75,
                memory_clock_frequency: 1200,
                engine_clock_frequency: 2400,
            },
        },
    }));
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 3,
        frame_index: 0,
        kind: HostEventKind::GpaSessionReset { session },
    }));
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 4,
        frame_index: 0,
        kind: HostEventKind::GpaSessionStatus { session, status: 0 },
    }));
    capture.frame_ops.push(FrameOp::HostEvent(HostEvent {
        sequence: 5,
        frame_index: 0,
        kind: HostEventKind::GpaSessionResults {
            session,
            sample_id: 4,
            size: 8,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        },
    }));
    submit(
        &mut capture,
        vec![
            Command::BeginGpaSession { session },
            Command::BeginGpaSample {
                session,
                info: GpaSampleBeginInfo {
                    sample_type: 0,
                    sample_internal_operations: false,
                    cache_flush_on_counter_collection: true,
                    sq_shader_mask_enable: false,
                    sq_shader_mask: 0,
                    perf_counters: vec![GpaPerfCounter {
                        block_type: 22,
                        block_instance: 0,
                        event_id: 0,
                    }],
                    streaming_perf_trace_sample_interval: 0,
                    perf_counter_device_memory_limit: 0,
                    sq_thread_trace_enable: false,
                    sq_thread_trace_suppress_instruction_tokens: false,
                    sq_thread_trace_device_memory_limit: 0,
                    timing_pre_sample: 0,
                    timing_post_sample: 0,
                },
                sample_id: 4,
            },
            Command::EndGpaSample {
                session,
                sample_id: 4,
            },
            Command::EndGpaSession { session },
            Command::CopyGpaSessionResults { session: clone },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let labels: Vec<&str> = frame
        .events
        .iter()
        .filter(|event| event.kind == EventKind::Query)
        .map(|event| event.label.as_str())
        .collect();
    assert!(
        labels
            .iter()
            .any(|label| label.contains("GPA clock mode profiling"))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.contains("GPA clocks memory 1200 MHz"))
    );
    assert!(labels.iter().any(|label| label.starts_with("Reset")));
    assert!(labels.iter().any(|label| label.contains("status ready")));
    assert!(
        labels
            .iter()
            .any(|label| label.contains("8 bytes, 8 captured"))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("BeginGpaSession("))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.contains("sample 4, cumulative, 1 counters"))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("EndGpaSample(") && label.contains("sample 4"))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("EndGpaSession("))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("CopyGpaSessionResults("))
    );
}

#[test]
fn begin_custom_resolve_redirects_draw_writes_to_the_resolve_attachment() {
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
    let mut add_image = |id_raw: u32, samples: u32| {
        let image = id(id_raw);
        let view = id(id_raw + 1);
        capture.objects.insert(
            image,
            Some(0),
            format!("image{id_raw}"),
            Object::Image(Image {
                extent: [16, 16, 1],
                format: 37,
                external_format: None,
                external_properties: None,
                migration_format: None,
                migration_sampled: false,
                mip_levels: 1,
                array_layers: 1,
                samples,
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
                initial_layout: 1,
                memory: MemoryBinding::default(),
                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        capture.objects.insert(
            view,
            Some(0),
            format!("view{id_raw}"),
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
                astc_decode: None,
            }),
        );
        (image, view)
    };
    let (color_image, color_view) = add_image(30, 4);
    let (resolve_image, resolve_view) = add_image(32, 1);
    let attachment = |view| Attachment {
        view,
        resolve_view: Some(resolve_view),
        resolve_mode: 0x20,
        resolve_layout: 2,
        layout: 2,
        flags: 0,
        load_op: 0,
        store_op: 0,
        clear: ClearValue::ZERO,
    };
    submit(
        &mut capture,
        vec![
            Command::BeginRendering {
                flags: 0x80,
                layer_count: 1,
                area: Rect {
                    offset: [0, 0],
                    extent: [16, 16],
                },
                view_mask: 0,
                colors: vec![attachment(color_view)],
                depth: None,
                stencil: None,
                shading_rate: None,
                density_map: None,
                tile_shading: None,
                multisampled_render_to_single_sampled: None,
                device_group: None,
            },
            Command::Draw {
                vertex_count: 3,
                instance_count: 1,
                first_vertex: 0,
                first_instance: 0,
            },
            Command::BeginCustomResolve,
            Command::Draw {
                vertex_count: 3,
                instance_count: 1,
                first_vertex: 0,
                first_instance: 0,
            },
            Command::EndRendering {
                fragment_density_offsets: Vec::new(),
            },
        ],
    );
    let frame = Frame::build(&capture, 0).unwrap();
    let draws: Vec<_> = frame
        .events
        .iter()
        .filter(|event| event.kind == EventKind::Draw)
        .collect();
    assert_eq!(draws.len(), 2);
    assert!(draws[0].edges.iter().any(|edge| {
        edge.resource == color_image
            && matches!(
                edge.access,
                ResourceAccess::Write | ResourceAccess::ReadWrite
            )
    }));
    assert!(
        draws[0]
            .edges
            .iter()
            .all(|edge| edge.resource != resolve_image)
    );
    assert!(draws[1].edges.iter().any(|edge| {
        edge.resource == resolve_image
            && matches!(
                edge.access,
                ResourceAccess::Write | ResourceAccess::ReadWrite
            )
    }));
    assert!(draws[1].edges.iter().all(|edge| {
        !(edge.resource == color_image
            && matches!(
                edge.access,
                ResourceAccess::Write | ResourceAccess::ReadWrite
            ))
    }));
    assert!(
        frame
            .events
            .iter()
            .any(|event| event.label == "BeginCustomResolve")
    );
}
