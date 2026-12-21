use std::collections::BTreeSet;
use std::path::Path;

use lampas_cli::report::{
    Validation, api_version, events, resources, submissions, summary, validate,
};
use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::Category;
use lampas_frame::{Capture, Frame, FrameOp};
use lampas_model::vulkan::{
    Buffer, DeviceInfo, DriverState, MemoryBinding, Object, QueueInfo, Shader, Submission,
    SubmissionKind,
};

fn validation() -> Validation {
    Validation {
        api: "Vulkan",
        format_version: lampas_format::FormatVersion::Current,
        chunks: 0,
        raw_bytes: 0,
        stored_bytes: 0,
        compressed_chunks: 0,
        ratio: 0.0,
        resources: 0,
        content_bytes: 0,
        content_resources: 0,
        content_capture: lampas_model::ContentCaptureStats::default(),
        dedup_blocks: 0,
        dedup_raw_bytes: 0,
        dedup_stored_bytes: 0,
        dedup_references: 0,
        dedup_reused_blocks: 0,
        dedup_reused_bytes: 0,
        events: 0,
        submissions: 0,
        presents: 0,
        warnings: 0,
        frame_warnings: 0,
        categories: Vec::new(),
        blockers: Vec::new(),
        warning_text: Vec::new(),
        unverifiable_features: 0,
    }
}

fn device_info() -> DeviceInfo {
    DeviceInfo {
        physical_device: 0,
        group_physical_devices: Vec::new(),
        api_version: 0,
        flags: 0,
        reserved_external_compute_queues: None,
        enabled_extensions: Vec::new(),
        enabled_features: Vec::new(),
        unknown_features: Vec::new(),
        queue_families: Vec::new(),
    }
}

fn buffer(size: u64) -> Object {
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
    })
}

#[test]
fn validate_reports_complete_and_minimal_contracts() {
    let mut full = validation();
    full.chunks = 12;
    full.raw_bytes = 1024;
    full.stored_bytes = 512;
    full.compressed_chunks = 5;
    full.ratio = 0.5;
    full.resources = 9;
    full.content_resources = 3;
    full.content_bytes = 2048;
    full.events = 7;
    full.submissions = 11;
    full.presents = 2;
    full.warnings = 4;
    full.frame_warnings = 1;
    full.unverifiable_features = 2;
    full.categories = vec![("Geometry", 2), ("Texture", 3)];
    full.blockers = vec!["bad thing".to_owned()];
    full.warning_text = vec!["plain".to_owned()];
    let text = validate(&full, Path::new("capture.lcap"));
    let expected = "\
valid capture.lcap
api Vulkan
formatVersion 1
chunks 12
raw 1KiB stored 512B ratio 50%
compressed 5
resources 9
content 3 2KiB
contentCapture captured=0 capturedBytes=0 skipped=0 skippedBytes=0 reused=0 reusedBytes=0
contentDedup blocks=0 references=0 reusedBlocks=0 rawBytes=0 storedBytes=0 savedBytes=0
events 7
submits 11 presents 2
warnings 4
frameWarnings 1
unverifiableFeatures 2
categories Geometry=2 Texture=3
blocker \"bad thing\"
warning plain
";
    assert_eq!(text, expected);
    let mut legacy = validation();
    legacy.format_version = lampas_format::FormatVersion::Legacy;
    assert!(
        validate(&legacy, Path::new("legacy.lcap")).contains("\nformatVersion 0\n"),
        "legacy capture validation should report format version 0"
    );
    let mut fractional = validation();
    fractional.ratio = 0.125;
    assert!(validate(&fractional, Path::new("c")).contains("ratio 12.5%"));
    let minimal = validation();
    let text = validate(&minimal, Path::new("minimal.lcap"));
    assert!(text.starts_with("valid minimal.lcap\napi Vulkan\n"));
    assert!(text.ends_with("categories \n"));
    assert!(!text.contains("unverifiableFeatures"));
    assert!(!text.contains("blocker "));
    assert!(!text.contains("warning "));
}

#[test]
fn validation_of_summarizes_capture_and_frame_facts() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    capture.stats.chunks = 4;
    capture.stats.stream.raw_bytes = 100;
    capture.stats.stream.stored_bytes = 50;
    capture.stats.stream.compressed_chunks = 1;
    capture.stats.stream.metadata_chunks = 2;
    capture
        .objects
        .insert(ObjectId::from_raw(1), None, "buffer".to_owned(), buffer(16));
    capture.warnings.push("warn".to_owned());
    capture.blockers.push("blocked".to_owned());
    let mut device = device_info();
    device.unknown_features = vec![11, 12];
    capture.devices.push(device);
    let mut frame = Frame::build(&capture, 0).unwrap();
    frame.warnings.push("frame-warn".to_owned());
    let item = Validation::of(&capture, &frame);
    assert_eq!(item.api, "Vulkan");
    assert_eq!(item.chunks, 4);
    assert_eq!(item.raw_bytes, 100);
    assert_eq!(item.stored_bytes, 50);
    assert_eq!(item.compressed_chunks, 1);
    assert_eq!(item.ratio, 0.5);
    assert_eq!(item.resources, 1);
    assert_eq!(item.content_resources, 0);
    assert_eq!(item.content_bytes, 0);
    assert_eq!(item.events, frame.events.len());
    assert_eq!(item.submissions, 0);
    assert_eq!(item.presents, 0);
    assert_eq!(item.warnings, 1);
    assert_eq!(item.frame_warnings, 1);
    assert_eq!(item.categories.len(), Category::ALL.len());
    assert!(
        item.categories
            .iter()
            .any(|(name, chunks)| *name == "metadata" && *chunks == 2)
    );
    assert_eq!(item.blockers, vec!["blocked".to_owned()]);
    assert_eq!(item.warning_text, vec!["warn".to_owned()]);
    assert_eq!(item.unverifiable_features, 2);
}

#[test]
fn report_summary_and_resources_expose_capture_structure() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    capture.file_bytes = 4096;
    capture.chunks = 3;
    capture.frames = vec![1, 2];
    capture.driver_states.insert(
        0,
        DriverState {
            physical_device: 0,
            compat_uuid: [0xab; 16],
            data: vec![0; 12],
        },
    );
    capture.warnings.push("warn".to_owned());
    capture
        .objects
        .insert(ObjectId::from_raw(1), None, "vbuf".to_owned(), buffer(16));
    capture.objects.insert(
        ObjectId::from_raw(2),
        None,
        "vs".to_owned(),
        Object::Shader(Shader { code: vec![0; 4] }),
    );
    capture.content_stats.insert(
        2,
        lampas_model::ContentCaptureStats {
            captured: 2,
            captured_bytes: 16,
            skipped: 1,
            skipped_bytes: 8,
            reused: 1,
            reused_bytes: 8,
        },
    );
    let frame = Frame::build(&capture, 2).unwrap();
    let text = summary(&capture, Path::new("capture.lcap"), &frame);
    for expected in [
        "file capture.lcap\n",
        "size 4KiB chunks=3\n",
        "api Vulkan\n",
        "formatVersion 1\n",
        "frames 1..2\n",
        "events 0 draw=0 dispatch=0 copy=0 clear=0 pass=0 barrier=0 query=0 marker=0\n",
        "objects 2 buffer=1 shader=1\n",
        "shaders 1 16B\n",
        "content 0 start=0 end=0 size=0B\n",
        "contentCapture captured=2 capturedBytes=16 skipped=1 skippedBytes=8 reused=1 reusedBytes=8\n",
        "submits 0 presents=0\n",
        "driverState physical=0 bytes=12B uuid=abababababababababababababababab\n",
        "warnings 1\nw warn\n",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    let listing = resources(&capture, 2, None, None);
    assert!(listing.starts_with("id kind label detail\n"), "{listing}");
    assert!(
        listing.contains("1 buffer vbuf size=16B usage=none mem=-\n"),
        "{listing}"
    );
    assert!(
        listing.contains("2 shader vs words=4 bytes=16\n"),
        "{listing}"
    );
    let buffers = resources(&capture, 2, Some("BUFFER"), None);
    assert!(buffers.contains("1 buffer"), "{buffers}");
    assert!(!buffers.contains("2 shader"), "{buffers}");
    let shaders = resources(&capture, 2, Some("shader"), None);
    assert!(shaders.contains("2 shader"), "{shaders}");
    assert!(!shaders.contains("1 buffer"), "{shaders}");
    let images = resources(&capture, 2, Some("image"), None);
    assert_eq!(images, "id kind label detail\nresources 0\n");
    let filter = BTreeSet::from([ObjectId::from_raw(2)]);
    let filtered = resources(&capture, 2, None, Some(&filter));
    assert!(filtered.contains("2 shader"), "{filtered}");
    assert!(!filtered.contains("1 buffer"), "{filtered}");
    assert_eq!(
        events(
            &capture,
            &frame,
            &lampas_query::EventFilter::default(),
            false,
            None
        ),
        "event depth kind queue submit [p=] [dep=] label\nevents 0\n"
    );
    assert_eq!(api_version(0), "0.0.0");
    assert_eq!(api_version((3 << 22) | (1023 << 12) | 4095), "3.1023.4095");
}

#[test]
fn image_view_detail_reports_nvx_handles_and_address() {
    use lampas_cli::report::detail;
    use lampas_model::vulkan::{ImageView, ImageViewAddress, ImageViewHandleKey, Object};
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    capture
        .objects
        .insert(ObjectId::from_raw(1), None, "view".to_owned(), buffer(16));
    capture.objects.insert(
        ObjectId::from_raw(2),
        None,
        "sampler".to_owned(),
        buffer(16),
    );
    capture.objects.insert(
        ObjectId::from_raw(3),
        None,
        "iv".to_owned(),
        Object::ImageView(ImageView {
            image: ObjectId::from_raw(1),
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
    capture.image_view_handles.insert(
        ImageViewHandleKey {
            view: ObjectId::from_raw(3),
            descriptor_type: 2,
            sampler: None,
            wide: false,
        },
        0x8,
    );
    capture.image_view_handles.insert(
        ImageViewHandleKey {
            view: ObjectId::from_raw(3),
            descriptor_type: 1,
            sampler: Some(ObjectId::from_raw(2)),
            wide: true,
        },
        0x0011_0000_0008,
    );
    capture.image_view_addresses.insert(
        ObjectId::from_raw(3),
        ImageViewAddress {
            view: ObjectId::from_raw(3),
            address: 0x700_0000,
            size: 1024,
        },
    );
    let entry = capture.objects.get(ObjectId::from_raw(3)).unwrap();
    let text = detail(&capture, 0, entry);
    assert!(text.contains("nvxHandles="), "{text}");
    assert!(
        text.contains("COMBINED_IMAGE_SAMPLER+sampler:64=0x1100000008"),
        "{text}"
    );
    assert!(text.contains("SAMPLED_IMAGE:32=0x8"), "{text}");
    assert!(text.contains("nvxAddress=0x7000000/1KiB"), "{text}");
}

#[test]
fn detail_reports_compression_controls_usage2_and_device_extension_properties() {
    use lampas_cli::report::detail;
    use lampas_model::vulkan::{
        BufferView, Image, ImageCompressionControl, PhysicalDeviceInfo,
        RayTracingInvocationReorderProperties, ShaderTileImageProperties, Swapchain,
    };
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    let image = ObjectId::from_raw(1);
    capture.objects.insert(
        image,
        None,
        "compressed".to_owned(),
        Object::Image(Image {
            extent: [8, 8, 1],
            format: 37,
            external_format: None,
            external_properties: None,
            migration_format: None,
            migration_sampled: false,
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            usage: 0x10,
            flags: 0,
            tiling: 1,
            image_type: 1,
            sharing_mode: 0,
            queue_families: Vec::new(),
            view_formats: Vec::new(),
            stencil_usage: None,
            external_handle_types: 0,
            downsample_factors: None,
            optical_flow_usage: None,
            tiling_control: None,
            compression: Some(ImageCompressionControl {
                flags: 2,
                plane_count: 2,
                fixed_rate_flags: vec![1 << 7, 1 << 11],
            }),
            initial_layout: 0,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        }),
    );
    let view = ObjectId::from_raw(2);
    capture.objects.insert(
        view,
        None,
        "view".to_owned(),
        Object::BufferView(BufferView {
            buffer: ObjectId::from_raw(9),
            format: 98,
            offset: 0,
            size: 64,
            usage_flags2: Some(0x1_0000_0040),
        }),
    );
    let swapchain = ObjectId::from_raw(3);
    capture.objects.insert(
        swapchain,
        None,
        "swap".to_owned(),
        Object::Swapchain(Swapchain {
            format: 44,
            extent: [64, 32],
            image_count: 2,
            present_mode: 2,
            present_timing: false,
            flags: 0,
            device_group_modes: 0,
            compression: Some(ImageCompressionControl {
                flags: 4,
                plane_count: 0,
                fixed_rate_flags: Vec::new(),
            }),
        }),
    );
    let text = detail(&capture, 0, capture.objects.get(image).unwrap());
    assert!(
        text.contains("compression=FIXED_RATE_EXPLICIT compressionPlanes=2 fixedRates=8BPC,12BPC"),
        "{text}"
    );
    let text = detail(&capture, 0, capture.objects.get(view).unwrap());
    assert!(
        text.contains("usage=INDEX_BUFFER|MEMORY_DECOMPRESSION_BIT_EXT"),
        "{text}"
    );
    let text = detail(&capture, 0, capture.objects.get(swapchain).unwrap());
    assert!(text.contains("compression=DISABLED"), "{text}");

    capture.physical_devices.push(PhysicalDeviceInfo {
        index: 0,
        name: "gpu".to_owned(),
        vendor_id: 1,
        device_id: 2,
        driver_version: 3,
        device_type: 2,
        api_version: 0x0040_0000,
        driver_name: "driver".to_owned(),
        driver_info: "info".to_owned(),
        memory_heaps: Vec::new(),
        memory_types: Vec::new(),
        queue_families: Vec::new(),
        noncoherent_atom: 256,
        timestamp_period: 1.0,
        device_uuid: [0; 16],
        driver_uuid: [0; 16],
        push_constant_bank: None,
        pipeline_binary: None,
        shader_instrumentation: None,
        shader_instrumentation_metrics: Vec::new(),
        external_compute_queue: None,
        shader_tile_image: Some(ShaderTileImageProperties {
            coherent_read_accelerated: true,
            read_sample_from_pixel_rate_invocation: false,
            read_from_helper_invocation: true,
        }),
        ray_tracing_invocation_reorder: Some(RayTracingInvocationReorderProperties {
            reordering_hint: 1,
            max_shader_binding_table_record_index: Some(4096),
        }),
        shader_split_barrier: Some(lampas_model::vulkan::ShaderSplitBarrierProperties {
            reserved_shared_memory: 128,
        }),
        shader_abort: Some(lampas_model::vulkan::ShaderAbortProperties {
            max_message_size: 2048,
        }),
        ycbcr_image_mipmap_formats: vec![lampas_model::vulkan::YcbcrImageMipmapFormat {
            format: 1000156000,
            image_type: 1,
            tiling: 0,
            usage: 0x10,
            flags: 0,
            pnext: vec![0x10, 0x1, 0x2],
            multi_level_views: true,
            multi_level_ycbcr_conversion: false,
            precise_level_dimensions: false,
        }],
        ycbcr_image_mipmaps: Some(lampas_model::vulkan::YcbcrImageMipmapsFeature {
            supported: true,
        }),
    });
    let frame = Frame::build(&capture, 0).unwrap();
    let text = summary(&capture, Path::new("capture.lcap"), &frame);
    assert!(
        text.contains(
            "shaderTileImage coherentReadAccelerated=1 readSampleFromPixelRateInvocation=0 readFromHelperInvocation=1\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("rayTracingInvocationReorder hint=REORDER maxSbtRecordIndex=4096\n"),
        "{text}"
    );
    assert!(
        text.contains("shaderSplitBarrier reservedSharedMemory=128\n"),
        "{text}"
    );
    assert!(
        text.contains("shaderAbort maxAbortMessageSize=2048\n"),
        "{text}"
    );
    assert!(
        text.contains("ycbcrImageMipmapsFeature supported=1\n"),
        "{text}"
    );
    assert!(
        text.contains("pnext=0x10,0x1,0x2 multiLevelViews=1"),
        "{text}"
    );
}

#[test]
fn detail_reports_ray_tracing_pipeline_flags2() {
    use lampas_cli::report::detail;
    use lampas_model::vulkan::RayTracingPipeline;
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    let id = ObjectId::from_raw(1);
    capture.objects.insert(
        id,
        None,
        "rt".to_owned(),
        Object::RayTracingPipeline(RayTracingPipeline {
            stages: Vec::new(),
            groups: Vec::new(),
            max_recursion_depth: 2,
            layout: ObjectId::NONE,
            libraries: Vec::new(),
            flags: 0,
            flags2: 0x8000_0000_0000,
            dynamic_states: Vec::new(),
            library_interface: None,
            allow_cluster_acceleration_structure: false,
            binaries: Vec::new(),
            nv: false,
        }),
    );
    let entry = capture.objects.get(id).unwrap();
    let text = detail(&capture, 0, entry);
    assert!(
        text.contains(
            "flags2=0x800000000000 (RAY_TRACING_ALLOW_MULTI_LEVEL_ACCELERATION_STRUCTURES_BIT_AMDX)"
        ),
        "{text}"
    );
}

#[test]
fn multi_device_capture_attributes_resources_and_submissions() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    capture.devices.push(device_info());
    capture.devices.push(device_info());
    capture.queues.insert(
        7,
        QueueInfo {
            id: 7,
            device: 0,
            family: 0,
            index: 0,
        },
    );
    capture.queues.insert(
        9,
        QueueInfo {
            id: 9,
            device: 1,
            family: 0,
            index: 0,
        },
    );
    capture
        .objects
        .insert(ObjectId::from_raw(11), Some(0), String::new(), buffer(16));
    capture
        .objects
        .insert(ObjectId::from_raw(12), Some(1), String::new(), buffer(16));
    let text = resources(&capture, 0, None, None);
    assert!(
        text.contains("11 buffer - size=16B usage=none mem=- device=0\n"),
        "{text}"
    );
    assert!(
        text.contains("12 buffer - size=16B usage=none mem=- device=1\n"),
        "{text}"
    );
    for (sequence, queue) in [(1u64, 7u32), (2, 9)] {
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence,
            queue,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: Vec::new(),
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
    }
    let text = submissions(&capture, 0);
    assert!(text.contains("d0.q7"), "{text}");
    assert!(text.contains("d1.q9"), "{text}");
}

#[test]
fn shader_trace_reports_typed_invocation_records() {
    let trace = lampas_replay::trace::Trace {
        pipeline: ObjectId::from_raw(16),
        shader: ObjectId::from_raw(15),
        shader_object: false,
        stage: lampas_shader::trace::TraceStage::Fragment,
        group: None,
        scope: lampas_shader::trace::TraceScope::Invocation(
            lampas_shader::trace::Invocation::Fragment { x: 3, y: 4 },
        ),
        points: vec![
            lampas_shader::trace::TracePoint {
                result_id: 7,
                instruction: "%7 = OpFAdd %float %5 %5".to_owned(),
                kind: lampas_shader::trace::ScalarKind::Float32,
                components: 1,
                memory: lampas_shader::trace::TraceMemory::Register,
                access: lampas_shader::trace::TraceAccess::Value,
                role: lampas_shader::trace::TraceRole::Value,
                subgroup: None,
                source: None,
            },
            lampas_shader::trace::TracePoint {
                result_id: 8,
                instruction: "%8 = OpCompositeConstruct %uint".to_owned(),
                kind: lampas_shader::trace::ScalarKind::Uint32,
                components: 2,
                memory: lampas_shader::trace::TraceMemory::Register,
                access: lampas_shader::trace::TraceAccess::Value,
                role: lampas_shader::trace::TraceRole::Value,
                subgroup: None,
                source: None,
            },
        ],
        records: vec![
            lampas_shader::trace::TraceRecord::point(
                None,
                0,
                vec![lampas_shader::trace::ScalarValue::Float32(1.5)],
            ),
            lampas_shader::trace::TraceRecord::point(
                None,
                1,
                vec![
                    lampas_shader::trace::ScalarValue::Uint32(7),
                    lampas_shader::trace::ScalarValue::Int32(-2),
                ],
            ),
        ],
        capacity: 4096,
        truncated: true,
    };
    let text = lampas_cli::report::shader_trace(&trace);
    let expected = "\
trace pipeline 16 shader 15 stage fragment invocation pixel 3,4 records 2 capacity 4096 truncated 1
1 %7 = OpFAdd %float %5 %5 => 1.5
2 %8 = OpCompositeConstruct %uint => 7,-2
";
    assert_eq!(text, expected);
    let view = lampas_query::view::ShaderTraceView::from_trace(&trace);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["pipeline"], 16);
    assert_eq!(json["shader"], 15);
    assert_eq!(json["shader_object"], false);
    assert_eq!(json["stage"], "fragment");
    assert_eq!(json["invocation"]["kind"], "fragment");
    assert_eq!(json["invocation"]["x"], 3);
    assert_eq!(json["invocation"]["y"], 4);
    assert_eq!(json["points"][0]["kind"], "float32");
    assert_eq!(json["records"][0]["index"], 1);
    assert_eq!(json["records"][0]["values"][0], 1.5);
    assert_eq!(json["records"][1]["values"][0], 7);
    assert_eq!(json["records"][1]["values"][1], -2);
    assert_eq!(json["truncated"], true);

    let trace = lampas_replay::trace::Trace {
        pipeline: ObjectId::from_raw(16),
        shader: ObjectId::from_raw(15),
        shader_object: false,
        stage: lampas_shader::trace::TraceStage::Geometry,
        group: None,
        scope: lampas_shader::trace::TraceScope::Invocation(
            lampas_shader::trace::Invocation::Geometry {
                primitive: 2,
                invocation: 1,
            },
        ),
        points: Vec::new(),
        records: Vec::new(),
        capacity: 8,
        truncated: false,
    };
    let text = lampas_cli::report::shader_trace(&trace);
    assert_eq!(
        text,
        "trace pipeline 16 shader 15 stage geometry invocation primitive 2 invocation 1 records 0 capacity 8 truncated 0\n"
    );
}

#[test]
fn shader_messages_report_invocation_site_and_text() {
    let messages = lampas_replay::message::Messages {
        event: 8,
        pipeline: ObjectId::from_raw(16),
        shader_object: false,
        group: None,
        sites: vec![lampas_shader::message::MessageSite {
            site: 0,
            stage: lampas_shader::reflect::ShaderStage::Fragment,
            format: "x=%d".to_owned(),
            arguments: vec![lampas_shader::message::MessageArgument {
                kind: lampas_shader::trace::ScalarKind::Int32,
                components: 1,
            }],
            source: None,
        }],
        records: vec![lampas_shader::message::Message {
            site: 0,
            stage: lampas_shader::reflect::ShaderStage::Fragment,
            invocation: lampas_shader::message::MessageInvocation::Fragment { x: 3.5, y: 4.0 },
            text: "line one\nx=7".to_owned(),
        }],
        capacity: 1024,
        truncated: true,
        validation: None,
    };
    let text = lampas_cli::report::messages(&messages);
    let expected = "\
messages event=8 pipeline=16 sites=1 count=1 capacity=1024 truncated 1
message 1 site=0 stage=fragment pixel 3,4 text=\"line one\\nx=7\"
";
    assert_eq!(text, expected);
    let view = lampas_query::view::MessagesView::new(
        messages.event,
        messages.pipeline.raw(),
        messages.shader_object,
        messages.group,
        &messages.sites,
        &messages.records,
        messages.capacity,
        messages.truncated,
        messages.validation.as_ref(),
    );
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["event"], 8);
    assert_eq!(json["pipeline"], 16);
    assert_eq!(json["capacity"], 1024);
    assert_eq!(json["truncated"], true);
    assert_eq!(json["sites"][0]["site"], 0);
    assert_eq!(json["sites"][0]["stage"], "fragment");
    assert_eq!(json["sites"][0]["format"], "x=%d");
    assert_eq!(json["sites"][0]["arguments"][0]["kind"], "int32");
    assert_eq!(json["records"][0]["index"], 1);
    assert_eq!(json["records"][0]["invocation"]["kind"], "fragment");
    assert_eq!(json["records"][0]["invocation"]["x"], 3.5);
    assert_eq!(json["records"][0]["text"], "line one\nx=7");
}

#[test]
fn shader_trace_source_filter_keeps_matching_records() {
    let point = |instruction: &str, file: &str, line: u32| lampas_shader::trace::TracePoint {
        result_id: 7,
        instruction: instruction.to_owned(),
        kind: lampas_shader::trace::ScalarKind::Float32,
        components: 1,
        memory: lampas_shader::trace::TraceMemory::Register,
        access: lampas_shader::trace::TraceAccess::Value,
        role: lampas_shader::trace::TraceRole::Value,
        subgroup: None,
        source: Some(lampas_shader::debug::SourceLocation::new(
            Some(file.to_owned()),
            line,
            3,
        )),
    };
    let trace = lampas_replay::trace::Trace {
        pipeline: ObjectId::from_raw(16),
        shader: ObjectId::from_raw(15),
        shader_object: false,
        stage: lampas_shader::trace::TraceStage::Fragment,
        group: None,
        scope: lampas_shader::trace::TraceScope::Invocation(
            lampas_shader::trace::Invocation::Fragment { x: 3, y: 4 },
        ),
        points: vec![
            point("a", "shaders/probe.hlsl", 10),
            point("b", "shaders/probe.hlsl", 12),
            point("c", "shaders/other.hlsl", 12),
        ],
        records: vec![
            lampas_shader::trace::TraceRecord::point(
                None,
                0,
                vec![lampas_shader::trace::ScalarValue::Float32(1.0)],
            ),
            lampas_shader::trace::TraceRecord::point(
                None,
                1,
                vec![lampas_shader::trace::ScalarValue::Float32(2.0)],
            ),
            lampas_shader::trace::TraceRecord::point(
                None,
                2,
                vec![lampas_shader::trace::ScalarValue::Float32(3.0)],
            ),
        ],
        capacity: 64,
        truncated: false,
    };
    let filters = vec![lampas_shader::debug::SourceFilter::parse("probe.hlsl:12").unwrap()];
    let text = lampas_cli::report::shader_trace_filtered(&trace, &filters);
    assert!(text.contains("records 1 "), "{text}");
    assert!(text.contains("1 shaders/probe.hlsl:12:3 b => 2"), "{text}");
    assert!(!text.contains(" => 1"), "{text}");
    assert!(!text.contains(" => 3"), "{text}");
    let view = lampas_query::view::ShaderTraceView::from_trace(&trace).with_source_filter(&filters);
    assert_eq!(view.records.len(), 1);
    assert_eq!(view.records[0].index, 1);
    assert_eq!(view.records[0].instruction.as_deref(), Some("b"));
    assert_eq!(view.records[0].description.as_deref(), Some("2"));
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["records"][0]["index"], 1);
    assert_eq!(json["records"][0]["source"]["line"], 12);
    assert!(
        lampas_shader::debug::SourceFilter::parse("probe.hlsl")
            .unwrap_err()
            .contains("FILE:LINE")
    );
}

#[test]
fn shader_trace_and_messages_report_source_locations() {
    let source = lampas_shader::debug::SourceLocation::new(Some("shader.hlsl".to_owned()), 12, 3);
    let trace = lampas_replay::trace::Trace {
        pipeline: ObjectId::from_raw(16),
        shader: ObjectId::from_raw(15),
        shader_object: false,
        stage: lampas_shader::trace::TraceStage::Fragment,
        group: None,
        scope: lampas_shader::trace::TraceScope::Invocation(
            lampas_shader::trace::Invocation::Fragment { x: 3, y: 4 },
        ),
        points: vec![lampas_shader::trace::TracePoint {
            result_id: 7,
            instruction: "%7 = OpFAdd %float %5 %5".to_owned(),
            kind: lampas_shader::trace::ScalarKind::Float32,
            components: 1,
            memory: lampas_shader::trace::TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: Some(source.clone()),
        }],
        records: vec![lampas_shader::trace::TraceRecord::point(
            None,
            0,
            vec![lampas_shader::trace::ScalarValue::Float32(1.5)],
        )],
        capacity: 64,
        truncated: false,
    };
    let text = lampas_cli::report::shader_trace(&trace);
    assert!(
        text.contains("1 shader.hlsl:12:3 %7 = OpFAdd %float %5 %5 => 1.5"),
        "{text}"
    );
    let json =
        serde_json::to_value(lampas_query::view::ShaderTraceView::from_trace(&trace)).unwrap();
    assert_eq!(json["points"][0]["source"]["file"], "shader.hlsl");
    assert_eq!(json["points"][0]["source"]["line"], 12);
    assert_eq!(json["points"][0]["source"]["column"], 3);
    assert_eq!(json["records"][0]["source"]["line"], 12);

    let messages = lampas_replay::message::Messages {
        event: 8,
        pipeline: ObjectId::from_raw(16),
        shader_object: false,
        group: None,
        sites: vec![lampas_shader::message::MessageSite {
            site: 0,
            stage: lampas_shader::reflect::ShaderStage::Fragment,
            format: "x=%d".to_owned(),
            arguments: vec![lampas_shader::message::MessageArgument {
                kind: lampas_shader::trace::ScalarKind::Int32,
                components: 1,
            }],
            source: Some(source),
        }],
        records: vec![lampas_shader::message::Message {
            site: 0,
            stage: lampas_shader::reflect::ShaderStage::Fragment,
            invocation: lampas_shader::message::MessageInvocation::Fragment { x: 3.5, y: 4.0 },
            text: "x=7".to_owned(),
        }],
        capacity: 1024,
        truncated: false,
        validation: None,
    };
    let text = lampas_cli::report::messages(&messages);
    assert!(
        text.contains("message 1 site=0 stage=fragment pixel 3,4 source=shader.hlsl:12:3 text=x=7"),
        "{text}"
    );
    let json = serde_json::to_value(lampas_query::view::MessagesView::new(
        messages.event,
        messages.pipeline.raw(),
        messages.shader_object,
        messages.group,
        &messages.sites,
        &messages.records,
        messages.capacity,
        messages.truncated,
        messages.validation.as_ref(),
    ))
    .unwrap();
    assert_eq!(json["sites"][0]["source"]["file"], "shader.hlsl");
    assert_eq!(json["sites"][0]["source"]["column"], 3);
}

#[test]
fn validation_report_section_prints_messages_and_counts_errors() {
    let report = lampas_replay::ValidationReport {
        messages: vec![
            "warning[validation] unused".to_owned(),
            "error[validation] invalid".to_owned(),
        ],
    };
    let mut text = String::from("probe\n");
    let errors = lampas_cli::report::validation(&mut text, Some(&report));
    assert_eq!(errors, 1);
    assert_eq!(
        text,
        "probe\nvalidate active messages=2\nv \"warning[validation] unused\"\nv \"error[validation] invalid\"\n"
    );
    let unchanged = lampas_cli::report::validation(&mut text, None);
    assert_eq!(unchanged, 0);
    assert_eq!(
        text,
        "probe\nvalidate active messages=2\nv \"warning[validation] unused\"\nv \"error[validation] invalid\"\n"
    );
}

#[test]
fn shader_trace_reports_workgroup_simulation_barriers_and_shared_memory() {
    let point = |result_id: u32,
                 instruction: &str,
                 kind: lampas_shader::trace::ScalarKind,
                 memory: lampas_shader::trace::TraceMemory,
                 access: lampas_shader::trace::TraceAccess| {
        lampas_shader::trace::TracePoint {
            result_id,
            instruction: instruction.to_owned(),
            kind,
            components: 1,
            memory,
            access,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        }
    };
    let trace = lampas_replay::trace::Trace {
        pipeline: ObjectId::from_raw(16),
        shader: ObjectId::from_raw(15),
        shader_object: false,
        stage: lampas_shader::trace::TraceStage::Compute,
        group: None,
        scope: lampas_shader::trace::TraceScope::Workgroup {
            workgroup: [1, 0, 0],
        },
        points: vec![
            point(
                1,
                "OpStore %shared %1",
                lampas_shader::trace::ScalarKind::Uint32,
                lampas_shader::trace::TraceMemory::Workgroup,
                lampas_shader::trace::TraceAccess::Write,
            ),
            point(
                2,
                "%2 = OpGroupNonUniformIAdd %uint",
                lampas_shader::trace::ScalarKind::Uint32,
                lampas_shader::trace::TraceMemory::Register,
                lampas_shader::trace::TraceAccess::Value,
            ),
        ],
        records: vec![
            lampas_shader::trace::TraceRecord::point(
                Some(0),
                0,
                vec![lampas_shader::trace::ScalarValue::Uint32(1)],
            ),
            lampas_shader::trace::TraceRecord::point(
                Some(1),
                0,
                vec![lampas_shader::trace::ScalarValue::Uint32(2)],
            ),
            lampas_shader::trace::TraceRecord::barrier(
                Some(0),
                lampas_shader::trace::BarrierKind::Control,
            ),
            lampas_shader::trace::TraceRecord::barrier(
                Some(1),
                lampas_shader::trace::BarrierKind::Control,
            ),
            lampas_shader::trace::TraceRecord::point(
                Some(0),
                1,
                vec![lampas_shader::trace::ScalarValue::Uint32(3)],
            ),
            lampas_shader::trace::TraceRecord::point(
                Some(1),
                1,
                vec![lampas_shader::trace::ScalarValue::Uint32(4)],
            ),
        ],
        capacity: 64,
        truncated: false,
    };
    let text = lampas_cli::report::shader_trace(&trace);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "trace pipeline 16 shader 15 stage compute scope workgroup=1,0,0 invocations 2 phases 2 consistent 1 records 6 capacity 64 truncated 0"
    );
    assert_eq!(
        lines[1],
        "1 inv0 OpStore %shared %1 => 1 memory=workgroup access=write"
    );
    assert_eq!(
        lines[2],
        "2 inv1 OpStore %shared %1 => 2 memory=workgroup access=write"
    );
    assert_eq!(lines[3], "3 inv0 barrier control");
    assert_eq!(lines[4], "4 inv1 barrier control");
    assert_eq!(lines[5], "5 inv0 %2 = OpGroupNonUniformIAdd %uint => 3");
    assert_eq!(lines[6], "6 inv1 %2 = OpGroupNonUniformIAdd %uint => 4");

    let view = lampas_query::view::ShaderTraceView::from_trace(&trace);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["workgroup"], serde_json::json!([1, 0, 0]));
    assert!(json.get("invocation").is_none());
    assert_eq!(json["simulation"]["invocations"], serde_json::json!([0, 1]));
    assert_eq!(json["simulation"]["consistent"], true);
    assert_eq!(
        json["simulation"]["phases"][0]["records"],
        serde_json::json!([0, 1])
    );
    assert_eq!(
        json["simulation"]["phases"][0]["barriers"],
        serde_json::json!([0, 1])
    );
    assert_eq!(
        json["simulation"]["phases"][1]["records"],
        serde_json::json!([4, 5])
    );
    assert_eq!(json["records"][0]["invocation"], 0);
    assert_eq!(json["records"][0]["memory"], "workgroup");
    assert_eq!(json["records"][2]["barrier"], "control");
    assert!(json["records"][2].get("point").is_none());

    let filtered = lampas_cli::report::shader_trace_filtered(
        &trace,
        &[lampas_shader::debug::SourceFilter::parse("none.hlsl:1").unwrap()],
    );
    assert!(filtered.contains("records 2 capacity 64"), "{filtered}");
    assert!(filtered.contains("barrier control"), "{filtered}");
    assert!(!filtered.contains("OpStore"), "{filtered}");
    let view = view
        .with_source_filter(&[lampas_shader::debug::SourceFilter::parse("none.hlsl:1").unwrap()]);
    assert_eq!(view.records.len(), 2);
    assert!(view.records.iter().all(|record| record.barrier.is_some()));
    let simulation = view
        .simulation
        .as_ref()
        .expect("barriers keep the simulation");
    assert!(simulation.consistent);
    assert_eq!(simulation.phases.len(), 2);
    assert!(
        simulation
            .phases
            .iter()
            .all(|phase| phase.records.is_empty())
    );
    assert_eq!(
        serde_json::to_value(&view).unwrap()["simulation"]["phases"][0]["barriers"],
        serde_json::json!([0, 1])
    );
}
