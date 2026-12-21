use lampas_core::binary::Writer;
use lampas_core::{Architecture, CaptureEnvironment, DeviceIdentity, ObjectId, OperatingSystem};
use lampas_format::ChunkId;
use lampas_format::FormatVersion;
use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_model::record::CommandRun;
use lampas_model::vulkan::{
    CaptureInfo, CaptureOverhead, ContentSamples, ContentStage, CustomBorderColorEvent,
    CustomBorderColorOp, DeviceInfo, DeviceQueue, DriverState, HostDescriptorRange,
    HostDescriptorWrite, ImageLayout, Indirect2Dispatch, InstanceInfo, LayoutRange,
    LinearImageMemory, MAX_DRIVER_STATE_BYTES, MemoryBinding, PhysicalDeviceInfo, QueryPoolReset,
    QueueInfo, RecordingBegin, RecordingInheritance, RenderPassTileShading, RenderingInheritance,
    ResourceDescriptor, SbtRegion, SemaphoreExternal, ShaderMapping, SubresourceMemory,
    SubresourceRange,
};
use lampas_model::{Error, Record};

fn round_trip(record: &Record) -> Record {
    let bytes = record.encode().unwrap();
    let decoded = Record::decode(record.chunk_id(), &bytes).unwrap();
    assert_eq!(decoded.chunk_id(), record.chunk_id());
    assert_eq!(decoded.encode().unwrap(), bytes);
    decoded
}

fn request(size: u64) -> HostDescriptorRange {
    HostDescriptorRange {
        memory: ObjectId::from_raw(8),
        offset: 128,
        size,
    }
}

#[test]
fn content_capture_records_round_trip() {
    let record = Record::ContentStats {
        frame: 2,
        stats: lampas_model::ContentCaptureStats {
            captured: 3,
            captured_bytes: 300,
            skipped: 1,
            skipped_bytes: 100,
            reused: 2,
            reused_bytes: 200,
        },
    };
    round_trip(&record);
    assert_eq!(
        lampas_model::ResourceAccess::Read.combine(lampas_model::ResourceAccess::Write),
        lampas_model::ResourceAccess::ReadWrite
    );
    assert!(lampas_model::ResourceAccess::ReadWrite.writes());
    assert!(!lampas_model::ResourceAccess::Read.writes());
}

#[test]
fn simple_record_variants_round_trip_and_report_identity() {
    let records = vec![
        Record::CaptureInfo(CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            api_version: 0x0042_0000,
            app_name: "sample app".to_owned(),
            app_version: 7,
            engine_name: "sample engine".to_owned(),
            engine_version: 9,
            started_unix_seconds: 1_700_000_000,
            process_id: 4242,
            executable: "/bin/sample".to_owned(),
        }),
        Record::CaptureEnvironment(CaptureEnvironment {
            os: OperatingSystem::Android,
            architecture: Architecture::AArch64,
            machine: None,
            device: Some(DeviceIdentity {
                serial: Some("serial".to_owned()),
                model: "model".to_owned(),
                build: "build".to_owned(),
                soc: "soc".to_owned(),
            }),
        }),
        Record::Instance(InstanceInfo {
            api_version: 0x0042_0000,
            enabled_layers: vec!["VK_LAYER_KHRONOS_validation".to_owned()],
            enabled_extensions: vec![
                "VK_KHR_swapchain".to_owned(),
                "VK_EXT_debug_utils".to_owned(),
            ],
        }),
        Record::PhysicalDevice(PhysicalDeviceInfo {
            index: 0,
            name: "Test GPU".to_owned(),
            vendor_id: 0x10DE,
            device_id: 0x1234,
            driver_version: 55,
            device_type: 2,
            api_version: 0x0042_0000,
            driver_name: "test driver".to_owned(),
            driver_info: "1.0".to_owned(),
            memory_heaps: Vec::new(),
            memory_types: Vec::new(),
            queue_families: Vec::new(),
            noncoherent_atom: 256,
            timestamp_period: 1.5,
            device_uuid: [7_u8; 16],
            driver_uuid: [9_u8; 16],
            push_constant_bank: None,
            pipeline_binary: None,
            shader_instrumentation: None,
            shader_instrumentation_metrics: Vec::new(),
            external_compute_queue: None,
            shader_tile_image: None,
            ray_tracing_invocation_reorder: None,
            shader_split_barrier: None,
            shader_abort: None,
            ycbcr_image_mipmap_formats: Vec::new(),
            ycbcr_image_mipmaps: None,
        }),
        Record::DriverState(DriverState {
            physical_device: 2,
            compat_uuid: [0x5a; 16],
            data: vec![0xde, 0xad, 0xbe, 0xef],
        }),
        Record::Device(DeviceInfo {
            physical_device: 1,
            group_physical_devices: vec![1, 0],
            api_version: 0x0042_0000,
            flags: 3,
            reserved_external_compute_queues: Some(2),
            enabled_extensions: vec!["VK_KHR_swapchain".to_owned()],
            enabled_features: Vec::new(),
            unknown_features: vec![0x10, 0x20],
            queue_families: vec![DeviceQueue {
                index: 2,
                flags: 1,
                count: 2,
                priorities: vec![0.5, 1.0],
            }],
        }),
        Record::Queue(QueueInfo {
            id: 3,
            device: 1,
            family: 2,
            index: 5,
        }),
        Record::ObjectMemory {
            id: ObjectId::from_raw(4),
            binding: MemoryBinding {
                memory: Some(ObjectId::from_raw(5)),
                offset: 256,
                size: 1024,
            },
        },
        Record::ObjectDestroyed(ObjectId::from_raw(991)),
        Record::ObjectNamed {
            id: ObjectId::from_raw(5),
            name: "main buffer".to_owned(),
        },
        Record::BufferAddress {
            buffer: ObjectId::from_raw(9),
            address: 0x0000_7F00_0000_1000,
        },
        Record::ImageLayout(ImageLayout {
            image: ObjectId::from_raw(3),
            ranges: vec![LayoutRange {
                range: SubresourceRange {
                    aspect: 3,
                    base_mip_level: 1,
                    level_count: 2,
                    base_array_layer: 4,
                    layer_count: 5,
                },
                layout: 5,
            }],
        }),
        Record::LinearImageMemory(LinearImageMemory {
            image: ObjectId::from_raw(3),
            subresources: vec![SubresourceMemory {
                aspect: 1,
                mip_level: 2,
                array_layer: 3,
                offset: 4096,
                size: 2048,
                row_pitch: 64,
                array_pitch: 128,
                depth_pitch: 256,
            }],
        }),
        Record::ContentHeader {
            resource: ObjectId::from_raw(23),
            stage: ContentStage::End,
            frame: 41,
        },
        Record::ContentSummary {
            resource: ObjectId::from_raw(4),
            stage: ContentStage::Start,
            frame: 9,
            bytes: 2048,
            source_samples: 1,
            samples: ContentSamples::Single,
        },
        Record::ContentSummary {
            resource: ObjectId::from_raw(6),
            stage: ContentStage::End,
            frame: 2,
            bytes: 8192,
            source_samples: 4,
            samples: ContentSamples::Sampled { samples: 2 },
        },
        Record::CommandBuffer {
            id: ObjectId::from_raw(8),
            recording: 14,
            level: 1,
            begin: RecordingBegin {
                usage: 2,
                inheritance: None,
                device_mask: None,
            },
        },
        Record::CommandIndex {
            runs: vec![
                CommandRun {
                    recording: 1,
                    offset: 0,
                    commands: 12,
                },
                CommandRun {
                    recording: 2,
                    offset: 4096,
                    commands: 0,
                },
            ],
        },
        Record::CommandIndex { runs: Vec::new() },
        Record::QueryPoolReset(QueryPoolReset {
            sequence: 77,
            pool: ObjectId::from_raw(12),
            frame_index: 5,
            first: 3,
            count: 8,
        }),
        Record::FrameBegin(17),
        Record::FrameEnd(3),
        Record::FrameSemaphores {
            frame: 9,
            signaled: vec![ObjectId::from_raw(11), ObjectId::from_raw(12)],
        },
        Record::FrameTimeline {
            frame: 4,
            values: vec![
                (ObjectId::from_raw(21), 7),
                (ObjectId::from_raw(22), 0x1_0000_0001),
            ],
        },
        Record::SemaphoreExternal(SemaphoreExternal {
            exported: ObjectId::from_raw(31),
            imported: None,
            handle_kind: 1,
            handle: 0x1234,
        }),
        Record::SemaphoreExternal(SemaphoreExternal {
            exported: ObjectId::from_raw(31),
            imported: Some(ObjectId::from_raw(32)),
            handle_kind: 2,
            handle: 9,
        }),
        Record::ShaderGroupHandles {
            pipeline: ObjectId::from_raw(31),
            first: 2,
            groups: 3,
            data: vec![0xDE, 0xAD, 0xBE, 0xEF],
        },
        Record::Indirect2Layout {
            recording: 5,
            command: 9,
            dispatch: Indirect2Dispatch {
                raygen: SbtRegion {
                    buffer: ObjectId::from_raw(1),
                    offset: 0,
                    stride: 32,
                    size: 128,
                },
                miss: SbtRegion {
                    buffer: ObjectId::from_raw(2),
                    offset: 8,
                    stride: 32,
                    size: 128,
                },
                hit: SbtRegion {
                    buffer: ObjectId::from_raw(3),
                    offset: 16,
                    stride: 32,
                    size: 128,
                },
                callable: SbtRegion {
                    buffer: ObjectId::from_raw(4),
                    offset: 24,
                    stride: 32,
                    size: 128,
                },
                width: 640,
                height: 480,
                depth: 1,
            },
        },
        Record::ReplayBlocker("unsupported extension".to_owned()),
        Record::CaptureOverhead(CaptureOverhead {
            session_nanos: 100,
            content_nanos: 200,
            content_snapshots: 3,
            readback_bytes: 4096,
            copied_bytes: 1024,
            copy_full_bytes: 512,
            stitch_bytes: 64,
            record_nanos: 300,
            record_commands: 40,
            drain_nanos: 50,
            gate_nanos: 60,
            join_nanos: 70,
            finalize_nanos: 80,
            watch_scans: 9,
            watch_fast_pages: 10,
            watch_slow_pages: 11,
            watch_fast_bytes: 12,
            watch_slow_bytes: 13,
            watch_nanos: 14,
        }),
        Record::Warning("capture gap detected".to_owned()),
    ];
    for record in &records {
        let decoded = round_trip(record);
        assert_eq!(
            format!("{decoded:?}"),
            format!("{record:?}"),
            "record {}",
            record.chunk_id()
        );
    }
    assert_eq!(Record::FrameBegin(0).category(), Category::Metadata);
    assert_eq!(
        Record::Warning(String::new()).category(),
        Category::Metadata
    );
    assert_eq!(
        Record::CommandIndex { runs: Vec::new() }.category(),
        Category::Command
    );
    assert_eq!(Record::FrameBegin(0).chunk_id(), ids::FRAME_BEGIN);
    assert_eq!(Record::FrameEnd(0).chunk_id(), ids::FRAME_END);
    let state = Record::DriverState(DriverState {
        physical_device: 0,
        compat_uuid: [1; 16],
        data: vec![2; 3],
    });
    assert_eq!(state.chunk_id(), ids::DRIVER_STATE);
    assert_eq!(state.category(), Category::Metadata);
    let mut writer = Writer::new();
    writer.u32(0);
    writer.bytes(&[0; 16]);
    writer.u32((MAX_DRIVER_STATE_BYTES + 1) as u32);
    assert!(matches!(
        Record::decode(ids::DRIVER_STATE, &writer.finish()),
        Err(Error::OutOfRange {
            kind: "application driver state bytes",
            ..
        })
    ));
    let oversized = DriverState {
        physical_device: 0,
        compat_uuid: [0; 16],
        data: vec![0; MAX_DRIVER_STATE_BYTES + 1],
    };
    let mut writer = Writer::new();
    assert!(matches!(
        oversized.encode(&mut writer),
        Err(Error::OutOfRange {
            kind: "application driver state bytes",
            ..
        })
    ));
}

#[test]
fn object_created_record_round_trips_wrapped_objects() {
    use lampas_model::vulkan::{
        ComputePipeline, Object, PipelineIndirectBuffer, PipelineLayout, PipelineStage,
        PushConstantRange, Specialization,
    };

    let records = vec![
        Record::ObjectCreated {
            id: ObjectId::from_raw(10),
            device: Some(3),
            name: "compute".to_owned(),
            object: Box::new(Object::ComputePipeline(ComputePipeline {
                layout: ObjectId::from_raw(3),
                stage: PipelineStage {
                    stage: 0x20,
                    module: ObjectId::from_raw(4),
                    entry_point: "main".to_owned(),
                    specialization: Specialization::default(),
                    mappings: Vec::<ShaderMapping>::new(),
                    node: None,
                },
                flags: 1,
                flags2: 2,
                indirect: Some(PipelineIndirectBuffer {
                    buffer: ObjectId::from_raw(5),
                    offset: 64,
                    size: 128,
                }),
                subpass_shading: None,
                binaries: vec![ObjectId::from_raw(6)],
            })),
        },
        Record::ObjectCreated {
            id: ObjectId::from_raw(11),
            device: None,
            name: "layout".to_owned(),
            object: Box::new(Object::PipelineLayout(PipelineLayout {
                flags: 0x0000_0002,
                set_layouts: vec![ObjectId::from_raw(3)],
                push_constants: vec![PushConstantRange {
                    stages: 0x10,
                    offset: 4,
                    size: 32,
                }],
            })),
        },
    ];
    for record in &records {
        let decoded = round_trip(record);
        assert_eq!(format!("{decoded:?}"), format!("{record:?}"));
    }
    let Record::ObjectCreated {
        object: boxed,
        device,
        ..
    } = round_trip(&records[0])
    else {
        panic!("expected object created record");
    };
    assert_eq!(device, Some(3));
    let Object::ComputePipeline(pipeline) = *boxed else {
        panic!("expected compute pipeline");
    };
    assert_eq!(
        pipeline.indirect,
        Some(PipelineIndirectBuffer {
            buffer: ObjectId::from_raw(5),
            offset: 64,
            size: 128,
        })
    );
    let Record::ObjectCreated { object: boxed, .. } = round_trip(&records[1]) else {
        panic!("expected object created record");
    };
    let Object::PipelineLayout(layout) = *boxed else {
        panic!("expected pipeline layout");
    };
    assert_eq!(layout.flags, 2);
    assert_eq!(layout.set_layouts, vec![ObjectId::from_raw(3)]);
    assert_eq!(layout.push_constants[0].size, 32);
}

#[test]
fn host_descriptor_records_round_trip_buffer_and_image_resources() {
    let buffer = Record::HostDescriptor(HostDescriptorWrite {
        sequence: 9,
        frame_index: 0,
        samplers: Vec::new(),
        resources: vec![ResourceDescriptor::Buffer {
            buffer: ObjectId::from_raw(7),
            offset: 16,
            size: 4096,
            descriptor_type: 7,
            format: 0,
        }],
        ranges: vec![request(16)],
    });
    let Record::HostDescriptor(write) = round_trip(&buffer) else {
        panic!("expected host descriptor record");
    };
    assert_eq!(write.sequence, 9);
    assert_eq!(write.frame_index, 0);
    assert_eq!(write.ranges.len(), 1);
    assert_eq!(write.ranges[0].memory, ObjectId::from_raw(8));
    assert_eq!(write.ranges[0].offset, 128);
    assert_eq!(write.ranges[0].size, 16);
    let ResourceDescriptor::Buffer {
        buffer: id,
        offset,
        size,
        descriptor_type,
        format,
    } = &write.resources[0]
    else {
        panic!("expected buffer descriptor");
    };
    assert_eq!(*id, ObjectId::from_raw(7));
    assert_eq!(*offset, 16);
    assert_eq!(*size, 4096);
    assert_eq!(*descriptor_type, 7);
    assert_eq!(*format, 0);

    let image = Record::HostDescriptor(HostDescriptorWrite {
        sequence: 10,
        frame_index: 2,
        samplers: Vec::new(),
        resources: vec![ResourceDescriptor::Image {
            image: ObjectId::from_raw(11),
            descriptor_type: 2,
            flags: 1,
            view_type: 0,
            format: 37,
            components: [0, 1, 2, 3],
            subresource: SubresourceRange {
                aspect: 1,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
            usage: 4,
            min_lod: Some(0.5f32.to_bits()),
            slice: Some((1, 2)),
            ycbcr_conversion: Some(ObjectId::from_raw(13)),
            astc_decode: Some(37),
            sample_weight: Some((1, 2, 3, 4, 5)),
            layout: 1,
        }],
        ranges: vec![HostDescriptorRange {
            memory: ObjectId::from_raw(12),
            offset: 64,
            size: 24,
        }],
    });
    let Record::HostDescriptor(write) = round_trip(&image) else {
        panic!("expected host descriptor record");
    };
    let ResourceDescriptor::Image {
        image,
        descriptor_type,
        flags,
        view_type,
        format,
        components,
        subresource,
        usage,
        min_lod,
        slice,
        ycbcr_conversion,
        astc_decode,
        sample_weight,
        layout,
    } = &write.resources[0]
    else {
        panic!("expected image descriptor");
    };
    assert_eq!(write.sequence, 10);
    assert_eq!(write.frame_index, 2);
    assert_eq!(*image, ObjectId::from_raw(11));
    assert_eq!(*descriptor_type, 2);
    assert_eq!(*flags, 1);
    assert_eq!(*view_type, 0);
    assert_eq!(*format, 37);
    assert_eq!(*components, [0, 1, 2, 3]);
    assert_eq!(subresource.aspect, 1);
    assert_eq!(subresource.level_count, 1);
    assert_eq!(*usage, 4);
    assert_eq!(*min_lod, Some(0.5f32.to_bits()));
    assert_eq!(*slice, Some((1, 2)));
    assert_eq!(*ycbcr_conversion, Some(ObjectId::from_raw(13)));
    assert_eq!(*astc_decode, Some(37));
    assert_eq!(*sample_weight, Some((1, 2, 3, 4, 5)));
    assert_eq!(*layout, 1);

    let tensor = Record::HostDescriptor(HostDescriptorWrite {
        sequence: 12,
        frame_index: 1,
        samplers: Vec::new(),
        resources: vec![ResourceDescriptor::Tensor {
            tensor: ObjectId::from_raw(15),
            descriptor_type: 1_000_460_000,
            flags: 0x8,
            format: 106,
        }],
        ranges: vec![request(32)],
    });
    let Record::HostDescriptor(write) = round_trip(&tensor) else {
        panic!("expected host descriptor record");
    };
    let ResourceDescriptor::Tensor {
        tensor,
        descriptor_type,
        flags,
        format,
    } = &write.resources[0]
    else {
        panic!("expected tensor descriptor");
    };
    assert_eq!(*tensor, ObjectId::from_raw(15));
    assert_eq!(*descriptor_type, 1_000_460_000);
    assert_eq!(*flags, 0x8);
    assert_eq!(*format, 106);
}

#[test]
fn host_descriptor_records_round_trip_samplers_and_border_colors() {
    use lampas_model::vulkan::{Sampler, SamplerCustomBorderColor};

    let sampler = Sampler {
        mag_filter: 0,
        min_filter: 1,
        mipmap_mode: 1,
        address_u: 2,
        address_v: 2,
        address_w: 2,
        anisotropy_enable: true,
        anisotropy: 4.0,
        compare_enable: false,
        compare: 0,
        mip_lod_bias: 0.0,
        min_lod: 0.0,
        max_lod: 64.0,
        border_color: 1_000_287_003,
        unnormalized: false,
        custom_border_color: Some(SamplerCustomBorderColor {
            color: [0x3fc00000, 0xc0100000, 0x40700000, 0x3f000000],
            format: 109,
        }),
        custom_border_color_index: Some(5),
        reduction_mode: Some(2),
        ycbcr_conversion: None,
    };
    let record = Record::HostDescriptor(HostDescriptorWrite {
        sequence: 11,
        frame_index: 3,
        resources: Vec::new(),
        samplers: vec![sampler],
        ranges: vec![HostDescriptorRange {
            memory: ObjectId::from_raw(14),
            offset: 256,
            size: 32,
        }],
    });
    let Record::HostDescriptor(write) = round_trip(&record) else {
        panic!("expected host descriptor record");
    };
    assert!(write.resources.is_empty());
    assert_eq!(write.samplers.len(), 1);
    let decoded = &write.samplers[0];
    assert_eq!(decoded.mag_filter, 0);
    assert_eq!(decoded.min_filter, 1);
    assert_eq!(decoded.address_w, 2);
    assert!(decoded.anisotropy_enable);
    assert_eq!(decoded.anisotropy, 4.0);
    assert_eq!(decoded.border_color, 1_000_287_003);
    assert_eq!(decoded.custom_border_color_index, Some(5));
    assert_eq!(decoded.reduction_mode, Some(2));
    let custom = decoded.custom_border_color.as_ref().expect("custom color");
    assert_eq!(
        custom.color,
        [0x3fc00000, 0xc0100000, 0x40700000, 0x3f000000]
    );
    assert_eq!(custom.format, 109);
    assert_eq!(write.ranges[0].memory, ObjectId::from_raw(14));
    assert_eq!(write.ranges[0].offset, 256);
    assert_eq!(write.ranges[0].size, 32);

    let register = Record::HostBorderColor(CustomBorderColorEvent {
        sequence: 21,
        frame_index: 4,
        device: 1,
        op: CustomBorderColorOp::Register {
            index: 7,
            color: SamplerCustomBorderColor {
                color: [0x3f800000, 0, 0xbf800000, 0x3f000000],
                format: 109,
            },
        },
    });
    assert_eq!(register.chunk_id(), ids::HOST_BORDER_COLOR);
    assert_eq!(register.category(), Category::Metadata);
    let Record::HostBorderColor(event) = round_trip(&register) else {
        panic!("expected border color event");
    };
    assert_eq!(event.sequence, 21);
    assert_eq!(event.frame_index, 4);
    assert_eq!(event.device, 1);
    assert_eq!(
        event.op,
        CustomBorderColorOp::Register {
            index: 7,
            color: SamplerCustomBorderColor {
                color: [0x3f800000, 0, 0xbf800000, 0x3f000000],
                format: 109,
            },
        }
    );
    let unregister = Record::HostBorderColor(CustomBorderColorEvent {
        sequence: 22,
        frame_index: 4,
        device: 0,
        op: CustomBorderColorOp::Unregister { index: 7 },
    });
    let Record::HostBorderColor(event) = round_trip(&unregister) else {
        panic!("expected border color event");
    };
    assert_eq!(event.sequence, 22);
    assert_eq!(event.op, CustomBorderColorOp::Unregister { index: 7 });
}

#[test]
fn record_decode_rejects_unknown_chunk_truncated_payload_and_trailing_bytes() {
    assert!(matches!(
        Record::decode(ChunkId::from_raw(0xFFFF_FFFF), &[0_u8; 4]).unwrap_err(),
        Error::UnknownChunk(_)
    ));
    assert!(matches!(
        Record::decode(ids::FRAME_END, &[1_u8, 2]),
        Err(Error::Binary(_))
    ));
    assert!(Record::decode(ids::OBJECT_NAMED, &[1_u8; 4]).is_err());
    assert!(Record::decode(ids::SHADER_GROUP_HANDLES, &[1_u8; 4]).is_err());
    assert!(Record::decode(ids::HOST_DESCRIPTOR, &[0_u8; 3]).is_err());
    let mut payload = 7_u32.to_le_bytes().to_vec();
    payload.push(1);
    assert!(matches!(
        Record::decode(ids::FRAME_BEGIN, &payload),
        Err(Error::Binary(_))
    ));
    let mut payload = 7_u32.to_le_bytes().to_vec();
    payload.push(1);
    assert!(Record::decode(ids::FRAME_END, &payload).is_err());
}

#[test]
fn recording_inheritance_round_trips_tile_shading() {
    let record = Record::CommandBuffer {
        id: ObjectId::from_raw(8),
        recording: 15,
        level: 1,
        begin: RecordingBegin {
            usage: 1,
            device_mask: Some(3),
            inheritance: Some(RecordingInheritance {
                render_pass: ObjectId::NONE,
                subpass: 1,
                framebuffer: ObjectId::NONE,
                occlusion_query: true,
                query_flags: 2,
                pipeline_statistics: 4,
                rendering: Some(RenderingInheritance {
                    flags: 1,
                    view_mask: 3,
                    color_formats: vec![37, 44],
                    depth_format: 126,
                    stencil_format: 127,
                    rasterization_samples: 4,
                }),
                tile_shading: Some(RenderPassTileShading {
                    flags: 3,
                    apron: [16, 8],
                }),
                custom_resolve: Some(lampas_model::vulkan::CustomResolve {
                    enabled: true,
                    color_formats: vec![37],
                    depth_format: 126,
                    stencil_format: 127,
                }),
                attachment_location: Some(lampas_model::vulkan::RenderingAttachmentLocation {
                    color_attachment_count: 2,
                    color_attachment_locations: vec![1, 0],
                }),
                input_attachment_index: Some(lampas_model::vulkan::RenderingInputAttachmentIndex {
                    color_attachment_count: 3,
                    color_attachment_input_indices: vec![4, 5, u32::MAX],
                    depth_input_attachment_index: Some(2),
                    stencil_input_attachment_index: None,
                }),
            }),
        },
    };
    let decoded = round_trip(&record);
    assert_eq!(format!("{decoded:?}"), format!("{record:?}"));
    let Record::CommandBuffer { begin, .. } = decoded else {
        panic!("expected command buffer record");
    };
    assert_eq!(begin.device_mask, Some(3));
}

#[test]
fn device_group_records_round_trip_arches_and_present_bindings() {
    use lampas_model::vulkan::{
        Acquire, Present, PresentSwapchain, SemaphoreSignal, SparseBind, Submission, SubmissionKind,
    };
    let records = vec![
        Record::Submit(Submission {
            sequence: 1,
            queue: 2,
            frame_index: 3,
            descriptor_sequence: 4,
            kind: SubmissionKind::Submit2,
            command_buffers: vec![lampas_model::vulkan::Recording {
                buffer: ObjectId::from_raw(7),
                recording: 8,
            }],
            command_buffer_device_masks: vec![0x3],
            waits: vec![SemaphoreSignal {
                semaphore: ObjectId::from_raw(9),
                value: 5,
                stage_mask: 0x10,
                device_index: 1,
            }],
            signals: vec![SemaphoreSignal {
                semaphore: ObjectId::from_raw(10),
                value: 0,
                stage_mask: 0x20,
                device_index: 1,
            }],
            fence: ObjectId::NONE,
            counter_pass_index: Some(1),
        }),
        Record::Acquire(Acquire {
            sequence: 2,
            queue: 0,
            swapchain: ObjectId::from_raw(11),
            image: ObjectId::from_raw(12),
            image_index: 1,
            semaphore: Some(ObjectId::from_raw(9)),
            device_mask: 0x3,
            frame_index: 3,
        }),
        Record::Present(Present {
            sequence: 3,
            queue: 0,
            frame_index: 3,
            present_id: 6,
            device_group_mode: 0x8,
            swapchains: vec![PresentSwapchain {
                swapchain: ObjectId::from_raw(11),
                image: ObjectId::from_raw(12),
                image_index: 1,
                device_mask: 0x2,
                timing: None,
            }],
            waits: vec![SemaphoreSignal {
                semaphore: ObjectId::from_raw(10),
                value: 0,
                stage_mask: 0,
                device_index: 0,
            }],
        }),
        Record::SparseBind(SparseBind {
            sequence: 4,
            queue: 0,
            frame_index: 3,
            resource_device_index: 1,
            memory_device_index: 1,
            buffers: Vec::new(),
            opaque_images: Vec::new(),
            images: Vec::new(),
            waits: Vec::new(),
            signals: Vec::new(),
        }),
    ];
    for record in &records {
        let decoded = round_trip(record);
        assert_eq!(format!("{decoded:?}"), format!("{record:?}"));
        assert_eq!(decoded.chunk_id(), record.chunk_id());
    }
}

#[test]
fn nvx_image_view_handle_records_round_trip() {
    use lampas_model::vulkan::{
        CombinedImageSamplerIndex, ImageViewAddress, ImageViewHandle, ImageViewHandleKey,
    };
    let handle = Record::ImageViewHandle(ImageViewHandle {
        key: ImageViewHandleKey {
            view: ObjectId::from_raw(7),
            descriptor_type: vk_descriptor_type::COMBINED_IMAGE_SAMPLER,
            sampler: Some(ObjectId::from_raw(8)),
            wide: true,
        },
        value: 0x0011_0000_000a,
    });
    assert_eq!(handle.chunk_id(), ids::IMAGE_VIEW_HANDLE);
    assert_eq!(handle.category(), Category::Metadata);
    let decoded = round_trip(&handle);
    let Record::ImageViewHandle(decoded) = decoded else {
        panic!("expected image view handle");
    };
    assert_eq!(decoded.key.view, ObjectId::from_raw(7));
    assert_eq!(decoded.key.descriptor_type, 1);
    assert_eq!(decoded.key.sampler, Some(ObjectId::from_raw(8)));
    assert!(decoded.key.wide);
    assert_eq!(decoded.value, 0x0011_0000_000a);

    let address = Record::ImageViewAddress(ImageViewAddress {
        view: ObjectId::from_raw(7),
        address: 0x700_0000,
        size: 1024,
    });
    assert_eq!(address.chunk_id(), ids::IMAGE_VIEW_ADDRESS);
    assert_eq!(round_trip(&address).chunk_id(), ids::IMAGE_VIEW_ADDRESS);

    let combined = Record::CombinedImageSamplerIndex(CombinedImageSamplerIndex {
        device: 1,
        image_view_index: 2,
        sampler_index: 3,
        index: 0x0000_0003_0000_0002,
    });
    assert_eq!(combined.chunk_id(), ids::COMBINED_IMAGE_SAMPLER_INDEX);
    let Record::CombinedImageSamplerIndex(decoded) = round_trip(&combined) else {
        panic!("expected combined image sampler index");
    };
    assert_eq!(decoded.device, 1);
    assert_eq!(decoded.image_view_index, 2);
    assert_eq!(decoded.sampler_index, 3);
    assert_eq!(decoded.index, 0x0000_0003_0000_0002);

    for (target, handle, tag) in [
        (
            lampas_model::vulkan::InternalHandleTarget::PhysicalDevice(0),
            0x1000_u64,
            0_u8,
        ),
        (
            lampas_model::vulkan::InternalHandleTarget::Device(1),
            0x2000,
            1,
        ),
        (
            lampas_model::vulkan::InternalHandleTarget::Queue(9),
            0x3000,
            2,
        ),
        (
            lampas_model::vulkan::InternalHandleTarget::CommandBuffer(ObjectId::from_raw(12)),
            0x4000,
            3,
        ),
    ] {
        let record =
            Record::InternalHandle(lampas_model::vulkan::InternalHandle { target, handle });
        assert_eq!(record.chunk_id(), ids::INTERNAL_HANDLE);
        assert_eq!(record.category(), Category::Metadata);
        let Record::InternalHandle(decoded) = round_trip(&record) else {
            panic!("expected internal handle");
        };
        assert_eq!(decoded.target, target);
        assert_eq!(decoded.handle, handle);
        let bytes = record.encode().unwrap();
        assert_eq!(bytes[0], tag);
    }
    let mut bad = Writer::new();
    bad.u8(9);
    bad.u32(1);
    bad.u64(2);
    assert!(matches!(
        Record::decode(ids::INTERNAL_HANDLE, &bad.finish()),
        Err(Error::UnknownTag {
            kind: "internal handle target",
            value: 9
        })
    ));
}

mod vk_descriptor_type {
    pub const COMBINED_IMAGE_SAMPLER: u32 = 1;
}

#[test]
fn indirect_acceleration_layout_record_round_trips_and_reports_identity() {
    use lampas_model::vulkan::{AddressPatch, ExecutionLayout, ResourceRange};
    let record = Record::IndirectAccelerationLayout {
        recording: 3,
        command: 7,
        layout: ExecutionLayout {
            ranges: vec![
                ResourceRange::read(ObjectId::from_raw(10), 0, 64),
                ResourceRange::write(ObjectId::from_raw(11), 128, 512),
            ],
            patches: vec![AddressPatch {
                buffer: ObjectId::from_raw(10),
                offset: 16,
            }],
        },
    };
    assert_eq!(record.chunk_id(), ids::INDIRECT_ACCELERATION_LAYOUT);
    assert_eq!(record.category(), Category::Metadata);
    let decoded = round_trip(&record);
    assert_eq!(decoded.chunk_id(), record.chunk_id());
    assert_eq!(format!("{decoded:?}"), format!("{record:?}"));
}

#[test]
fn shader_instrumentation_values_and_extension_properties_round_trip() {
    let record =
        Record::ShaderInstrumentationValues(lampas_model::vulkan::ShaderInstrumentationValues {
            instrumentation: ObjectId::from_raw(7),
            result: 5,
            flags: 3,
            metric_count: 2,
            blocks: vec![lampas_model::vulkan::ShaderInstrumentationMetricBlock {
                result_index: 1,
                result_sub_index: 2,
                stages: 0x10,
                basic_block_index: 4,
                counters: vec![11, 22],
            }],
        });
    let decoded = round_trip(&record);
    assert_eq!(decoded.chunk_id(), ids::SHADER_INSTRUMENTATION_VALUES);
    assert_eq!(format!("{decoded:?}"), format!("{record:?}"));

    let physical = Record::PhysicalDevice(PhysicalDeviceInfo {
        index: 0,
        name: "extension gpu".to_owned(),
        vendor_id: 1,
        device_id: 2,
        driver_version: 3,
        device_type: 2,
        api_version: 0x0042_0000,
        driver_name: "driver".to_owned(),
        driver_info: "info".to_owned(),
        memory_heaps: Vec::new(),
        memory_types: Vec::new(),
        queue_families: Vec::new(),
        noncoherent_atom: 256,
        timestamp_period: 1.0,
        device_uuid: [1; 16],
        driver_uuid: [2; 16],
        push_constant_bank: Some(lampas_model::vulkan::PushConstantBankProperties {
            max_graphics_push_constant_banks: 4,
            max_compute_push_constant_banks: 2,
            max_graphics_push_data_banks: 3,
            max_compute_push_data_banks: 1,
        }),
        pipeline_binary: Some(lampas_model::vulkan::PipelineBinaryProperties {
            internal_cache: true,
            internal_cache_control: true,
            prefers_internal_cache: false,
            precompiled_internal_cache: true,
            compressed_data: true,
        }),
        shader_instrumentation: Some(lampas_model::vulkan::ShaderInstrumentationProperties {
            num_metrics: 2,
            per_basic_block_granularity: true,
        }),
        shader_instrumentation_metrics: vec![
            lampas_model::vulkan::ShaderInstrumentationMetric {
                name: "cycles".to_owned(),
                description: "shader cycles".to_owned(),
            },
            lampas_model::vulkan::ShaderInstrumentationMetric {
                name: "waves".to_owned(),
                description: "shader waves".to_owned(),
            },
        ],
        external_compute_queue: Some(lampas_model::vulkan::ExternalComputeQueueProperties {
            external_data_size: 16,
            max_external_queues: 2,
        }),
        shader_tile_image: Some(lampas_model::vulkan::ShaderTileImageProperties {
            coherent_read_accelerated: true,
            read_sample_from_pixel_rate_invocation: false,
            read_from_helper_invocation: true,
        }),
        ray_tracing_invocation_reorder: Some(
            lampas_model::vulkan::RayTracingInvocationReorderProperties {
                reordering_hint: 1,
                max_shader_binding_table_record_index: Some(4096),
            },
        ),
        shader_split_barrier: Some(lampas_model::vulkan::ShaderSplitBarrierProperties {
            reserved_shared_memory: 64,
        }),
        shader_abort: Some(lampas_model::vulkan::ShaderAbortProperties {
            max_message_size: 4096,
        }),
        ycbcr_image_mipmap_formats: vec![lampas_model::vulkan::YcbcrImageMipmapFormat {
            format: 1000156000,
            image_type: 1,
            tiling: 0,
            usage: 0x10,
            flags: 0,
            pnext: vec![0x7, 0x11],
            multi_level_views: true,
            multi_level_ycbcr_conversion: false,
            precise_level_dimensions: true,
        }],
        ycbcr_image_mipmaps: Some(lampas_model::vulkan::YcbcrImageMipmapsFeature {
            supported: true,
        }),
    });
    let decoded = round_trip(&physical);
    assert_eq!(decoded.chunk_id(), ids::PHYSICAL_DEVICE);
    assert_eq!(format!("{decoded:?}"), format!("{physical:?}"));

    let Record::PhysicalDevice(info) = &physical else {
        panic!("expected physical device record");
    };
    for version in [FormatVersion::Legacy, FormatVersion::V1] {
        let mut writer = Writer::new();
        info.encode_versioned(&mut writer, version).unwrap();
        let payload = writer.finish();
        let decoded = Record::decode_versioned(ids::PHYSICAL_DEVICE, &payload, version).unwrap();
        let Record::PhysicalDevice(decoded) = decoded else {
            panic!("expected physical device record");
        };
        assert_eq!(decoded.ycbcr_image_mipmaps, None);
        assert_eq!(decoded.ycbcr_image_mipmap_formats.len(), 1);
        assert!(decoded.ycbcr_image_mipmap_formats[0].pnext.is_empty());
        assert!(decoded.ycbcr_image_mipmap_formats[0].multi_level_views);
    }
}

#[test]
fn content_fragments_diff_resolve_and_validate() {
    use std::collections::BTreeMap;

    use lampas_model::{
        ContentFragment, ContentFragmentSource, ContentRange, ContentReuseMap, ContentSource,
        ContentStage, diff_content_spans, resolve_content_fragments,
    };
    let baseline = [1u8, 2, 3, 4, 5, 6, 7, 8];
    let current = [1u8, 2, 9, 9, 5, 6, 7, 8];
    let ranges = [
        ContentRange::new(0, 2),
        ContentRange::new(2, 2),
        ContentRange::new(4, 4),
    ];
    let spans = diff_content_spans(&baseline, &current, &ranges).unwrap();
    assert_eq!(spans.len(), 3);
    assert!(spans[0].reused && !spans[1].reused && spans[2].reused);
    assert_eq!((spans[0].offset, spans[0].len), (0, 2));
    assert_eq!((spans[1].offset, spans[1].len), (2, 2));
    assert_eq!((spans[2].offset, spans[2].len), (4, 4));
    assert!(diff_content_spans(&baseline, &current, &[ContentRange::new(0, 4)]).is_none());

    let resource = ObjectId::from_raw(7);
    let mut contents = BTreeMap::new();
    contents.insert((1, resource, ContentStage::Start), vec![0u8; 8]);
    let reuses = ContentReuseMap::new();
    let mut fragments = BTreeMap::new();
    fragments.insert(
        (2, resource, ContentStage::Start),
        vec![
            ContentFragment {
                offset: 0,
                len: 4,
                total: 8,
                source: ContentFragmentSource::Reuse(ContentSource::new(1, ContentStage::Start)),
            },
            ContentFragment::data(4, 8, vec![7u8; 4]),
        ],
    );
    fragments.insert(
        (2, resource, ContentStage::End),
        vec![
            ContentFragment {
                offset: 0,
                len: 2,
                total: 8,
                source: ContentFragmentSource::Reuse(ContentSource::new(2, ContentStage::Start)),
            },
            ContentFragment::data(2, 8, vec![9u8; 2]),
            ContentFragment {
                offset: 4,
                len: 4,
                total: 8,
                source: ContentFragmentSource::Reuse(ContentSource::new(2, ContentStage::Start)),
            },
        ],
    );
    fragments.insert(
        (3, resource, ContentStage::Start),
        vec![ContentFragment {
            offset: 0,
            len: 8,
            total: 8,
            source: ContentFragmentSource::Reuse(ContentSource::new(2, ContentStage::End)),
        }],
    );
    let part_reuses = resolve_content_fragments(fragments.clone(), &mut contents, &reuses).unwrap();
    assert_eq!(
        contents.get(&(2, resource, ContentStage::Start)).unwrap(),
        &vec![0, 0, 0, 0, 7, 7, 7, 7]
    );
    assert_eq!(
        contents.get(&(2, resource, ContentStage::End)).unwrap(),
        &vec![0, 0, 9, 9, 7, 7, 7, 7]
    );
    assert_eq!(
        contents.get(&(3, resource, ContentStage::Start)).unwrap(),
        &vec![0, 0, 9, 9, 7, 7, 7, 7]
    );
    assert_eq!(part_reuses.len(), 3);

    let mut gap = BTreeMap::new();
    gap.insert(
        (4, resource, ContentStage::Start),
        vec![
            ContentFragment::data(0, 8, vec![1u8; 2]),
            ContentFragment::data(4, 8, vec![1u8; 4]),
        ],
    );
    assert!(resolve_content_fragments(gap, &mut contents, &reuses).is_err());

    let mut missing = BTreeMap::new();
    missing.insert(
        (4, resource, ContentStage::Start),
        vec![ContentFragment {
            offset: 0,
            len: 8,
            total: 8,
            source: ContentFragmentSource::Reuse(ContentSource::new(1, ContentStage::End)),
        }],
    );
    assert!(
        resolve_content_fragments(missing, &mut contents, &reuses)
            .unwrap_err()
            .message
            .contains("missing")
    );

    let mut same_frame = BTreeMap::new();
    same_frame.insert(
        (4, resource, ContentStage::Start),
        vec![ContentFragment {
            offset: 0,
            len: 8,
            total: 8,
            source: ContentFragmentSource::Reuse(ContentSource::new(4, ContentStage::End)),
        }],
    );
    assert!(resolve_content_fragments(same_frame, &mut contents, &reuses).is_err());

    let mut cycle = BTreeMap::new();
    cycle.insert(
        (5, resource, ContentStage::End),
        vec![ContentFragment {
            offset: 0,
            len: 8,
            total: 8,
            source: ContentFragmentSource::Reuse(ContentSource::new(5, ContentStage::Start)),
        }],
    );
    cycle.insert(
        (5, resource, ContentStage::Start),
        vec![ContentFragment {
            offset: 0,
            len: 8,
            total: 8,
            source: ContentFragmentSource::Reuse(ContentSource::new(5, ContentStage::End)),
        }],
    );
    assert!(resolve_content_fragments(cycle, &mut contents, &reuses).is_err());
}

#[test]
fn content_reuse_resolves_cross_frame_chains_and_validates_sources() {
    use lampas_model::{
        ContentContents, ContentReuseMap, ContentSource, ContentStage, resolve_content,
        validate_content_reuse,
    };
    let resource = ObjectId::from_raw(4);
    let mut contents = ContentContents::new();
    contents.insert((1, resource, ContentStage::Start), vec![1, 2, 3]);
    let mut reuses = ContentReuseMap::new();
    let start_source = ContentSource::new(1, ContentStage::Start);
    reuses.insert((2, resource, ContentStage::Start), start_source);
    validate_content_reuse(
        &contents,
        &reuses,
        resource,
        2,
        ContentStage::Start,
        start_source,
    )
    .unwrap();
    reuses.insert(
        (2, resource, ContentStage::End),
        ContentSource::new(2, ContentStage::Start),
    );
    validate_content_reuse(
        &contents,
        &reuses,
        resource,
        2,
        ContentStage::End,
        ContentSource::new(2, ContentStage::Start),
    )
    .unwrap();
    assert_eq!(
        resolve_content(&contents, &reuses, 2, resource, ContentStage::End),
        Some(&[1u8, 2, 3][..])
    );
    assert_eq!(
        resolve_content(&contents, &reuses, 2, resource, ContentStage::Start),
        Some(&[1u8, 2, 3][..])
    );
    reuses.insert(
        (3, resource, ContentStage::Start),
        ContentSource::new(2, ContentStage::End),
    );
    validate_content_reuse(
        &contents,
        &reuses,
        resource,
        3,
        ContentStage::Start,
        ContentSource::new(2, ContentStage::End),
    )
    .unwrap();
    assert_eq!(
        resolve_content(&contents, &reuses, 3, resource, ContentStage::Start),
        Some(&[1u8, 2, 3][..])
    );
    reuses.insert(
        (4, resource, ContentStage::Start),
        ContentSource::new(9, ContentStage::End),
    );
    assert!(
        validate_content_reuse(
            &contents,
            &reuses,
            resource,
            4,
            ContentStage::Start,
            ContentSource::new(9, ContentStage::End),
        )
        .is_err()
    );
    reuses.insert(
        (5, resource, ContentStage::Start),
        ContentSource::new(5, ContentStage::End),
    );
    assert!(
        validate_content_reuse(
            &contents,
            &reuses,
            resource,
            5,
            ContentStage::Start,
            ContentSource::new(5, ContentStage::End),
        )
        .is_err()
    );
    reuses.insert(
        (6, resource, ContentStage::Start),
        ContentSource::new(7, ContentStage::End),
    );
    assert!(
        validate_content_reuse(
            &contents,
            &reuses,
            resource,
            6,
            ContentStage::Start,
            ContentSource::new(7, ContentStage::End),
        )
        .is_err()
    );
    contents.insert((6, resource, ContentStage::Start), vec![9]);
    reuses.remove(&(6, resource, ContentStage::Start));
    assert!(
        validate_content_reuse(
            &contents,
            &reuses,
            resource,
            6,
            ContentStage::Start,
            ContentSource::new(1, ContentStage::Start),
        )
        .is_err()
    );
}
