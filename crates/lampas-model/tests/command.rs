use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_image::ClearValue;
use lampas_model::Error;
use lampas_model::vulkan::command::tag;
use lampas_model::vulkan::command::{put_device_group_render_pass, put_rect};
use lampas_model::vulkan::{
    AccelerationStructureBuild, BufferSlice, BuildGeometry, BuildRange, BuildRanges, Command,
    ComputePipeline, DeviceGroupRenderPass, ExtGeneratedCommandsInfo, GeneratedCommandsInfo,
    HostEvent, HostEventKind, Indirect2Dispatch, IndirectBuild, MicromapBuild, MicromapGeometry,
    MicromapUsageCount, Object, PipelineLayout, PipelineStage, PushConstantRange, Rect, SbtRegion,
    Specialization, SubresourceLayers, SubresourceRange,
};

fn sample_range() -> SubresourceRange {
    SubresourceRange {
        aspect: 1,
        base_mip_level: 1,
        level_count: 2,
        base_array_layer: 2,
        layer_count: 3,
    }
}

fn region(buffer: u32) -> SbtRegion {
    SbtRegion {
        buffer: ObjectId::from_raw(buffer),
        offset: u64::from(buffer) * 8,
        stride: 32,
        size: 128,
    }
}

#[test]
fn subresource_range_normalization_coverage_and_intersection() {
    let range = sample_range();
    let normalized = range.normalized(4, 6);
    assert_eq!(normalized, range);
    let mut past_end = sample_range();
    past_end.base_mip_level = 99;
    past_end.base_array_layer = 99;
    past_end.level_count = 99;
    past_end.layer_count = 99;
    assert_eq!(
        past_end.normalized(4, 6),
        SubresourceRange {
            aspect: 1,
            base_mip_level: 3,
            level_count: 1,
            base_array_layer: 5,
            layer_count: 1,
        }
    );
    let zero_extent = sample_range().normalized(0, 0);
    assert_eq!(zero_extent.base_mip_level, 0);
    assert_eq!(zero_extent.level_count, 1);
    assert_eq!(zero_extent.base_array_layer, 0);
    assert_eq!(zero_extent.layer_count, 1);
    let mut zero_counts = sample_range();
    zero_counts.level_count = 0;
    zero_counts.layer_count = 0;
    let normalized = zero_counts.normalized(8, 8);
    assert_eq!(normalized.level_count, 1);
    assert_eq!(normalized.layer_count, 1);

    let layers = SubresourceRange::of_layers(SubresourceLayers {
        aspect: 3,
        mip_level: 2,
        base_array_layer: 5,
        layer_count: 4,
    });
    assert_eq!(
        (layers.aspect, layers.base_mip_level, layers.level_count),
        (3, 2, 1)
    );
    assert_eq!((layers.base_array_layer, layers.layer_count), (5, 4));
    let zero_layers = SubresourceRange::of_layers(SubresourceLayers {
        aspect: 1,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 0,
    });
    assert_eq!(zero_layers.layer_count, 1);

    assert!(range.covers(1, 1, 2));
    assert!(range.covers(1, 2, 4));
    assert!(!range.covers(1, 0, 2));
    assert!(!range.covers(1, 3, 2));
    assert!(!range.covers(1, 1, 5));
    assert!(!range.covers(2, 1, 2));
    assert!(range.covers(0, 1, 2));
    let combined = SubresourceRange { aspect: 7, ..range };
    assert!(combined.covers(4, 1, 2));
    assert!(combined.covers(2, 2, 3));
    assert!(!combined.covers(8, 1, 2));

    let overlapping = SubresourceRange {
        base_mip_level: 2,
        ..range
    };
    assert!(range.intersects(overlapping));
    assert_eq!(range.intersects(overlapping), overlapping.intersects(range));
    assert!(!range.intersects(SubresourceRange {
        base_mip_level: 3,
        ..range
    }));
    assert!(!range.intersects(SubresourceRange {
        base_array_layer: 5,
        ..range
    }));
    assert!(!range.intersects(SubresourceRange { aspect: 2, ..range }));
}

#[test]
fn build_ranges_expose_direct_indirect_and_empty_entries() {
    let ranges = BuildRanges::Direct(vec![
        BuildRange {
            primitive_count: 10,
            primitive_offset: 1,
            first_vertex: 2,
            transform_offset: 3,
        },
        BuildRange {
            primitive_count: 20,
            primitive_offset: 0,
            first_vertex: 0,
            transform_offset: 4,
        },
    ]);
    assert_eq!(ranges.counts(), vec![10, 20]);
    assert_eq!(ranges.direct().unwrap().len(), 2);
    assert!(ranges.indirect().is_none());
    assert_eq!(ranges.range(0).unwrap().primitive_count, 10);
    assert_eq!(ranges.range(1).unwrap().transform_offset, 4);
    assert!(ranges.range(2).is_none());

    let indirect = IndirectBuild {
        address: BufferSlice {
            buffer: ObjectId::from_raw(4),
            offset: 64,
        },
        stride: 16,
        geometry_count: 3,
    };
    let ranges = BuildRanges::Indirect {
        indirect,
        max_primitive_counts: vec![5, 6, 7],
    };
    assert_eq!(ranges.counts(), vec![5, 6, 7]);
    assert!(ranges.direct().is_none());
    let (found, counts) = ranges.indirect().unwrap();
    assert_eq!(found.stride, 16);
    assert_eq!(found.geometry_count, 3);
    assert_eq!(found.address.offset, 64);
    assert_eq!(counts, &[5, 6, 7]);
    assert!(ranges.range(0).is_none());

    let empty = BuildRanges::Direct(Vec::new());
    assert!(empty.counts().is_empty());
    assert!(empty.direct().unwrap().is_empty());
    assert!(empty.range(0).is_none());
}

#[test]
fn commands_classify_actions_and_expose_sbt_regions() {
    let actions = [
        Command::Draw {
            vertex_count: 3,
            instance_count: 1,
            first_vertex: 0,
            first_instance: 0,
        },
        Command::Dispatch { x: 1, y: 1, z: 1 },
        Command::DrawMeshTasks {
            group_count_x: 1,
            group_count_y: 1,
            group_count_z: 1,
        },
        Command::FillBuffer {
            buffer: ObjectId::NONE,
            offset: 0,
            size: 4,
            data: 0,
        },
        Command::ClearColorImage {
            image: ObjectId::NONE,
            layout: 0,
            value: ClearValue::ZERO,
            ranges: Vec::new(),
        },
        Command::CopyMemory {
            regions: Vec::new(),
        },
        Command::ConvertCooperativeVectorMatrix {
            conversions: Vec::new(),
        },
    ];
    assert!(actions.iter().all(Command::is_action));
    let states = [
        Command::EndRenderPass {
            fragment_density_offsets: Vec::new(),
        },
        Command::EndRendering {
            fragment_density_offsets: Vec::new(),
        },
        Command::MarkerEnd,
        Command::BindPipeline {
            bind_point: 0,
            pipeline: ObjectId::NONE,
        },
        Command::SetDeviceMask { mask: 1 },
        Command::NextSubpass {
            subpass_contents: 0,
            fragment_density_offsets: Vec::new(),
        },
        Command::ConditionalRenderingEnd,
    ];
    assert!(states.iter().all(|command| !command.is_action()));

    let trace = Command::TraceRays {
        raygen: region(1),
        miss: region(2),
        hit: region(3),
        callable: region(4),
        width: 8,
        height: 8,
        depth: 1,
    };
    let regions = trace.sbt_regions().unwrap();
    assert_eq!(regions[0].buffer.raw(), 1);
    assert_eq!(regions[3].buffer.raw(), 4);
    assert!(
        Command::Dispatch { x: 1, y: 1, z: 1 }
            .sbt_regions()
            .is_none()
    );
    assert!(Command::MarkerEnd.sbt_regions().is_none());

    let dispatch = Indirect2Dispatch {
        raygen: region(1),
        miss: region(2),
        hit: region(3),
        callable: region(4),
        width: 640,
        height: 480,
        depth: 1,
    };
    let regions = dispatch.regions();
    assert_eq!(regions[0].buffer, ObjectId::from_raw(1));
    assert_eq!(regions[1].buffer, ObjectId::from_raw(2));
    assert_eq!(regions[2].buffer, ObjectId::from_raw(3));
    assert_eq!(regions[3].offset, 32);
    let default = SbtRegion::default();
    assert_eq!(default.buffer, ObjectId::NONE);
    assert_eq!(default.offset, 0);
}

#[test]
fn heap_transform_feedback_and_bind_commands_decode_operands() {
    let mut writer = Writer::new();
    writer.u8(tag::BIND_RESOURCE_HEAP);
    writer.u32(7);
    writer.u64(0x1000);
    writer.u64(0x2000);
    writer.u64(0x40);
    writer.u64(0x80);
    writer.u8(tag::BIND_SAMPLER_HEAP);
    writer.u32(8);
    writer.u64(0x3000);
    writer.u64(0x4000);
    writer.u64(0);
    writer.u64(0x200);
    writer.u8(tag::PUSH_DATA);
    writer.u32(16);
    writer.count(4).unwrap();
    writer.bytes(&[1, 2, 3, 4]);
    writer.u32(3);
    writer.u8(tag::BIND_DESCRIPTOR_BUFFER_EMBEDDED_SAMPLERS);
    writer.u32(1_000_165_000);
    writer.u32(9);
    writer.u32(3);
    writer.u8(tag::BIND_SHADING_RATE_IMAGE);
    writer.u32(11);
    writer.u32(4);
    writer.u8(tag::WRITE_BUFFER_MARKER2);
    writer.u64(0x10000);
    writer.u32(7);
    writer.u64(0x40);
    writer.u32(0x1234);
    writer.u8(tag::UPDATE_PIPELINE_INDIRECT_BUFFER);
    writer.u32(7);
    writer.u8(tag::BIND_PIPELINE_SHADER_GROUP);
    writer.u32(0);
    writer.u32(9);
    writer.u32(2);
    writer.u8(tag::BIND_TRANSFORM_FEEDBACK_BUFFERS);
    writer.u32(1);
    writer.count(2).unwrap();
    writer.u32(4);
    writer.u64(16);
    writer.bool(true);
    writer.u64(64);
    writer.u32(1);
    writer.u32(5);
    writer.u64(0);
    writer.bool(false);
    writer.u32(2);
    writer.u8(tag::BEGIN_TRANSFORM_FEEDBACK);
    writer.u32(0);
    writer.count(1).unwrap();
    writer.u32(6);
    writer.u64(32);
    writer.u32(3);
    writer.u8(tag::END_TRANSFORM_FEEDBACK);
    writer.u32(0);
    writer.count(0).unwrap();
    writer.u8(tag::DRAW_INDIRECT_BYTE_COUNT);
    writer.u32(2);
    writer.u32(3);
    writer.u32(7);
    writer.u64(8);
    writer.u32(16);
    writer.u32(12);
    writer.u32(4);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);

    match Command::decode(&mut reader).unwrap() {
        Command::BindResourceHeap {
            buffer,
            offset,
            size,
            reserved_offset,
            reserved_size,
        } => {
            assert_eq!(buffer, ObjectId::from_raw(7));
            assert_eq!(offset, 0x1000);
            assert_eq!(size, 0x2000);
            assert_eq!(reserved_offset, 0x40);
            assert_eq!(reserved_size, 0x80);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::BindSamplerHeap { buffer, size, .. } => {
            assert_eq!(buffer, ObjectId::from_raw(8));
            assert_eq!(size, 0x4000);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::PushData { offset, bank, data } => {
            assert_eq!(offset, 16);
            assert_eq!(bank, 3);
            assert_eq!(data, [1, 2, 3, 4]);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::BindDescriptorBufferEmbeddedSamplers {
            bind_point,
            layout,
            set,
        } => {
            assert_eq!(bind_point, 1_000_165_000);
            assert_eq!(layout, ObjectId::from_raw(9));
            assert_eq!(set, 3);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::BindShadingRateImage { view, layout } => {
            assert_eq!(view, ObjectId::from_raw(11));
            assert_eq!(layout, 4);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::WriteBufferMarker2 {
            stage,
            buffer,
            offset,
            marker,
        } => {
            assert_eq!(stage, 0x10000);
            assert_eq!(buffer, ObjectId::from_raw(7));
            assert_eq!(offset, 0x40);
            assert_eq!(marker, 0x1234);
        }
        command => panic!("unexpected command {command:?}"),
    }
    let update = Command::decode(&mut reader).unwrap();
    assert!(matches!(
        update,
        Command::UpdatePipelineIndirectBuffer { pipeline } if pipeline == ObjectId::from_raw(7)
    ));
    let group = Command::decode(&mut reader).unwrap();
    assert!(matches!(
        group,
        Command::BindPipelineShaderGroup {
            bind_point: 0,
            pipeline,
            group: 2,
        } if pipeline == ObjectId::from_raw(9)
    ));
    match Command::decode(&mut reader).unwrap() {
        Command::BindTransformFeedbackBuffers {
            first_binding,
            buffers,
        } => {
            assert_eq!(first_binding, 1);
            assert_eq!(buffers.len(), 2);
            assert_eq!(buffers[0].buffer, ObjectId::from_raw(4));
            assert_eq!(buffers[0].offset, 16);
            assert_eq!(buffers[0].size, Some(64));
            assert_eq!(buffers[0].address_flags, 1);
            assert_eq!(buffers[1].size, None);
            assert_eq!(buffers[1].address_flags, 2);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::BeginTransformFeedback {
            first_counter,
            counters,
        } => {
            assert_eq!(first_counter, 0);
            assert_eq!(counters.len(), 1);
            assert_eq!(counters[0].buffer, ObjectId::from_raw(6));
            assert_eq!(counters[0].offset, 32);
            assert_eq!(counters[0].address_flags, 3);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::EndTransformFeedback { counters, .. } => assert!(counters.is_empty()),
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::DrawIndirectByteCount {
            instance_count,
            first_instance,
            counter,
            counter_offset,
            counter_value_offset,
            vertex_stride,
            address_flags,
        } => {
            assert_eq!(instance_count, 2);
            assert_eq!(first_instance, 3);
            assert_eq!(counter, ObjectId::from_raw(7));
            assert_eq!(counter_offset, 8);
            assert_eq!(counter_value_offset, 16);
            assert_eq!(vertex_stride, 12);
            assert_eq!(address_flags, 4);
        }
        command => panic!("unexpected command {command:?}"),
    }
    reader.finish().unwrap();
}

#[test]
fn micromap_acceleration_and_generated_commands_decode_operands() {
    let build = MicromapBuild {
        destination: ObjectId::from_raw(31),
        kind: 0,
        flags: 2,
        mode: 1,
        usage_counts: vec![
            MicromapUsageCount {
                format: 1,
                count: 7,
                subdivision_level: 3,
            },
            MicromapUsageCount {
                format: 2,
                count: 9,
                subdivision_level: 0,
            },
        ],
        data: BufferSlice {
            buffer: ObjectId::from_raw(32),
            offset: 64,
        },
        scratch: BufferSlice {
            buffer: ObjectId::from_raw(33),
            offset: 128,
        },
        triangle_array: BufferSlice {
            buffer: ObjectId::from_raw(34),
            offset: 256,
        },
        triangle_stride: 8,
    };
    let mut writer = Writer::new();
    writer.u8(tag::BUILD_MICROMAPS);
    writer.count(1).unwrap();
    lampas_model::vulkan::command::put_micromap_build(&mut writer, &build).unwrap();
    writer.u8(tag::COPY_MICROMAP);
    writer.u32(31);
    writer.u32(35);
    writer.u32(0);
    writer.u8(tag::COPY_MICROMAP_TO_MEMORY);
    writer.u32(31);
    writer.u32(36);
    writer.u64(4);
    writer.u32(1);
    writer.u8(tag::COPY_MEMORY_TO_MICROMAP);
    writer.u32(36);
    writer.u64(8);
    writer.u32(35);
    writer.u32(2);
    writer.u8(tag::WRITE_MICROMAPS_PROPERTIES);
    writer.count(2).unwrap();
    writer.u32(31);
    writer.u32(35);
    writer.u32(3);
    writer.u32(37);
    writer.u32(5);
    writer.u8(tag::COPY_ACCELERATION_STRUCTURE_TO_MEMORY);
    writer.u32(41);
    writer.u32(42);
    writer.u64(24);
    writer.u32(1);
    writer.u8(tag::COPY_MEMORY_TO_ACCELERATION_STRUCTURE);
    writer.u32(43);
    writer.u64(48);
    writer.u32(44);
    writer.u32(2);

    let geometry = BuildGeometry::Triangles {
        flags: 0,
        vertex: BufferSlice {
            buffer: ObjectId::from_raw(2),
            offset: 0,
        },
        vertex_format: 0,
        vertex_stride: 12,
        max_vertex: 5,
        index: None,
        index_type: 1_000_265_000,
        transform: None,
        micromap: Some(MicromapGeometry {
            micromap: ObjectId::from_raw(3),
            index_type: 1,
            index_buffer: Some(BufferSlice {
                buffer: ObjectId::from_raw(4),
                offset: 8,
            }),
            index_stride: 4,
            base_triangle: 7,
            khr: false,
            usage_counts: vec![MicromapUsageCount {
                format: 1,
                count: 2,
                subdivision_level: 3,
            }],
        }),
    };
    let acceleration = AccelerationStructureBuild {
        destination: ObjectId::from_raw(51),
        source: Some(ObjectId::from_raw(52)),
        ty: 1_000_648_000,
        flags: 4,
        mode: 2,
        geometries: vec![geometry],
        ranges: BuildRanges::Direct(vec![BuildRange {
            primitive_count: 2,
            primitive_offset: 1,
            first_vertex: 3,
            transform_offset: 4,
        }]),
        scratch: BufferSlice {
            buffer: ObjectId::from_raw(53),
            offset: 16,
        },
    };
    writer.u8(tag::BUILD_ACCELERATION_STRUCTURES);
    writer.count(1).unwrap();
    writer.u32(acceleration.destination.raw());
    writer.bool(true);
    writer.u32(acceleration.source.unwrap().raw());
    writer.u32(acceleration.ty);
    writer.u32(acceleration.flags);
    writer.u32(acceleration.mode);
    writer.count(acceleration.geometries.len()).unwrap();
    lampas_model::vulkan::command::put_geometry(&mut writer, &acceleration.geometries[0]).unwrap();
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &acceleration.scratch);
    lampas_model::vulkan::command::put_build_ranges(&mut writer, &acceleration.ranges).unwrap();
    let info = GeneratedCommandsInfo::Ext(ExtGeneratedCommandsInfo {
        shader_stages: 0x20,
        execution_set: ObjectId::from_raw(9),
        layout: ObjectId::from_raw(10),
        indirect: BufferSlice {
            buffer: ObjectId::from_raw(11),
            offset: 0x40,
        },
        indirect_size: 0x80,
        preprocess: BufferSlice {
            buffer: ObjectId::from_raw(12),
            offset: 0x100,
        },
        preprocess_size: 0x200,
        max_sequence_count: 3,
        sequence_count: Some(BufferSlice {
            buffer: ObjectId::from_raw(13),
            offset: 0x300,
        }),
        max_draw_count: 4,
        shaders: vec![ObjectId::from_raw(14)],
        is_preprocessed: true,
    });
    writer.u8(tag::EXECUTE_GENERATED_COMMANDS);
    info.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);

    match Command::decode(&mut reader).unwrap() {
        Command::BuildMicromaps { builds } => {
            assert_eq!(builds.len(), 1);
            let decoded = &builds[0];
            assert_eq!(decoded.destination, ObjectId::from_raw(31));
            assert_eq!(decoded.flags, 2);
            assert_eq!(decoded.mode, 1);
            assert_eq!(decoded.usage_counts.len(), 2);
            assert_eq!(decoded.usage_counts[0].subdivision_level, 3);
            assert_eq!(decoded.data.buffer, ObjectId::from_raw(32));
            assert_eq!(decoded.scratch.offset, 128);
            assert_eq!(decoded.triangle_array.offset, 256);
            assert_eq!(decoded.triangle_stride, 8);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::CopyMicromap {
            source,
            destination,
            mode,
        } => {
            assert_eq!(source, ObjectId::from_raw(31));
            assert_eq!(destination, ObjectId::from_raw(35));
            assert_eq!(mode, 0);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::CopyMicromapToMemory {
            source,
            destination,
            mode,
        } => {
            assert_eq!(source, ObjectId::from_raw(31));
            assert_eq!(destination.buffer, ObjectId::from_raw(36));
            assert_eq!(destination.offset, 4);
            assert_eq!(mode, 1);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::CopyMemoryToMicromap {
            source,
            destination,
            mode,
        } => {
            assert_eq!(source.buffer, ObjectId::from_raw(36));
            assert_eq!(source.offset, 8);
            assert_eq!(destination, ObjectId::from_raw(35));
            assert_eq!(mode, 2);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::WriteMicromapsProperties {
            micromaps,
            query_type,
            pool,
            first,
        } => {
            assert_eq!(micromaps, [ObjectId::from_raw(31), ObjectId::from_raw(35)]);
            assert_eq!(query_type, 3);
            assert_eq!(pool, ObjectId::from_raw(37));
            assert_eq!(first, 5);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::CopyAccelerationStructureToMemory {
            source,
            destination,
            mode,
        } => {
            assert_eq!(source, ObjectId::from_raw(41));
            assert_eq!(destination.buffer, ObjectId::from_raw(42));
            assert_eq!(destination.offset, 24);
            assert_eq!(mode, 1);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::CopyMemoryToAccelerationStructure {
            source,
            destination,
            mode,
        } => {
            assert_eq!(source.buffer, ObjectId::from_raw(43));
            assert_eq!(source.offset, 48);
            assert_eq!(destination, ObjectId::from_raw(44));
            assert_eq!(mode, 2);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::BuildAccelerationStructures { builds } => {
            assert_eq!(builds.len(), 1);
            let decoded = &builds[0];
            assert_eq!(decoded.destination, ObjectId::from_raw(51));
            assert_eq!(decoded.source, Some(ObjectId::from_raw(52)));
            assert_eq!(decoded.flags, 4);
            assert_eq!(decoded.mode, 2);
            assert_eq!(decoded.scratch.offset, 16);
            assert_eq!(decoded.ranges.counts(), vec![2]);
            let BuildGeometry::Triangles { micromap, .. } = &decoded.geometries[0] else {
                panic!("expected triangles geometry");
            };
            let micromap = micromap.as_ref().expect("micromap survives");
            assert_eq!(micromap.micromap, ObjectId::from_raw(3));
            assert_eq!(micromap.index_type, 1);
            assert_eq!(
                micromap.index_buffer,
                Some(BufferSlice {
                    buffer: ObjectId::from_raw(4),
                    offset: 8,
                })
            );
            assert_eq!(micromap.index_stride, 4);
            assert_eq!(micromap.base_triangle, 7);
            assert_eq!(micromap.usage_counts[0].count, 2);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::ExecuteGeneratedCommands {
            info: GeneratedCommandsInfo::Ext(decoded),
        } => {
            assert_eq!(decoded.shader_stages, 0x20);
            assert_eq!(decoded.execution_set, ObjectId::from_raw(9));
            assert_eq!(decoded.layout, ObjectId::from_raw(10));
            assert_eq!(decoded.indirect.buffer, ObjectId::from_raw(11));
            assert_eq!(decoded.indirect.offset, 0x40);
            assert_eq!(decoded.indirect_size, 0x80);
            assert_eq!(decoded.preprocess.buffer, ObjectId::from_raw(12));
            assert_eq!(decoded.preprocess_size, 0x200);
            assert_eq!(decoded.max_sequence_count, 3);
            assert_eq!(
                decoded.sequence_count,
                Some(BufferSlice {
                    buffer: ObjectId::from_raw(13),
                    offset: 0x300,
                })
            );
            assert_eq!(decoded.max_draw_count, 4);
            assert_eq!(decoded.shaders, vec![ObjectId::from_raw(14)]);
            assert!(decoded.is_preprocessed);
        }
        command => panic!("unexpected command {command:?}"),
    }
    reader.finish().unwrap();

    assert!(matches!(
        Command::decode(&mut Reader::new(&[250])),
        Err(Error::UnknownTag {
            kind: "command",
            value: 250
        })
    ));
    assert!(Command::decode(&mut Reader::new(&[tag::DRAW, 0, 0])).is_err());
    let pipeline = ComputePipeline {
        layout: ObjectId::from_raw(3),
        stage: PipelineStage {
            stage: 0x20,
            module: ObjectId::from_raw(4),
            entry_point: "main".to_owned(),
            specialization: Specialization::default(),
            mappings: Vec::new(),
            node: None,
        },
        flags: 1,
        flags2: 2,
        indirect: None,
        subpass_shading: None,
        binaries: Vec::new(),
    };
    let object = Object::ComputePipeline(pipeline);
    let mut writer = Writer::new();
    object.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    assert!(matches!(
        Object::decode(&mut Reader::new(&bytes)).unwrap(),
        Object::ComputePipeline(_)
    ));
    let layout = Object::PipelineLayout(PipelineLayout {
        flags: 2,
        set_layouts: vec![ObjectId::from_raw(3)],
        push_constants: vec![PushConstantRange {
            stages: 0x10,
            offset: 4,
            size: 32,
        }],
    });
    let mut writer = Writer::new();
    layout.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let Object::PipelineLayout(decoded) = Object::decode(&mut Reader::new(&bytes)).unwrap() else {
        panic!("expected pipeline layout");
    };
    assert_eq!(decoded.flags, 2);
    assert_eq!(decoded.push_constants[0].size, 32);
}

#[test]
fn resolve_image_preserves_command_variant_and_mode() {
    let region = lampas_model::vulkan::ImageResolve {
        source_subresource: SubresourceLayers {
            aspect: 2,
            mip_level: 1,
            base_array_layer: 0,
            layer_count: 1,
        },
        source_offset: [0, 0, 0],
        destination_subresource: SubresourceLayers {
            aspect: 2,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        destination_offset: [0, 0, 0],
        extent: [4, 4, 1],
    };
    let mut writer = Writer::new();
    for (resolve2, mode) in [
        (false, None),
        (true, None),
        (
            true,
            Some(lampas_model::vulkan::ResolveImageMode {
                flags: 1,
                resolve: 2,
                stencil: 4,
            }),
        ),
    ] {
        writer.u8(tag::RESOLVE_IMAGE);
        writer.u32(1);
        writer.u32(2);
        writer.u32(3);
        writer.u32(4);
        writer.bool(resolve2);
        match &mode {
            Some(mode) => {
                writer.bool(true);
                writer.u32(mode.flags);
                writer.u32(mode.resolve);
                writer.u32(mode.stencil);
            }
            None => writer.bool(false),
        }
        writer.count(1).unwrap();
        lampas_model::vulkan::command::put_image_resolve(&mut writer, &region);
    }
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    for (resolve2, mode) in [
        (false, None),
        (true, None),
        (
            true,
            Some(lampas_model::vulkan::ResolveImageMode {
                flags: 1,
                resolve: 2,
                stencil: 4,
            }),
        ),
    ] {
        match Command::decode(&mut reader).unwrap() {
            Command::ResolveImage {
                source,
                destination,
                source_layout,
                destination_layout,
                resolve2: decoded_resolve2,
                mode: decoded_mode,
                regions,
            } => {
                assert_eq!(source, ObjectId::from_raw(1));
                assert_eq!(destination, ObjectId::from_raw(2));
                assert_eq!(source_layout, 3);
                assert_eq!(destination_layout, 4);
                assert_eq!(decoded_resolve2, resolve2);
                assert_eq!(
                    decoded_mode.map(|mode| mode.flags),
                    mode.map(|mode| mode.flags)
                );
                assert_eq!(
                    decoded_mode.map(|mode| mode.resolve),
                    mode.map(|mode| mode.resolve)
                );
                assert_eq!(
                    decoded_mode.map(|mode| mode.stencil),
                    mode.map(|mode| mode.stencil)
                );
                assert_eq!(regions.len(), 1);
                assert_eq!(regions[0].source_subresource.aspect, 2);
                assert_eq!(regions[0].source_subresource.mip_level, 1);
                assert_eq!(regions[0].destination_subresource.aspect, 2);
                assert_eq!(regions[0].extent, [4, 4, 1]);
            }
            command => panic!("unexpected command {command:?}"),
        }
    }
    reader.finish().unwrap();
}

#[test]
fn optical_flow_execute_and_bind_events_round_trip_all_fields() {
    let regions = vec![
        Rect {
            offset: [4, 8],
            extent: [32, 16],
        },
        Rect {
            offset: [64, 0],
            extent: [8, 8],
        },
    ];
    let mut writer = Writer::new();
    writer.u8(tag::OPTICAL_FLOW_EXECUTE);
    writer.u32(17);
    writer.u32(2);
    writer.count(regions.len()).unwrap();
    for region in &regions {
        lampas_model::vulkan::command::put_rect(&mut writer, region);
    }
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::OpticalFlowExecute {
        session,
        flags,
        regions: decoded,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*session, ObjectId::from_raw(17));
    assert_eq!(*flags, 2);
    assert_eq!(decoded, &regions);
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "OpticalFlowExecute(#17, 2 regions, flags 0x2)"
    );

    let event = HostEvent {
        sequence: 9,
        frame_index: 3,
        kind: HostEventKind::OpticalFlowBind {
            session: ObjectId::from_raw(17),
            binding: 4,
            view: ObjectId::from_raw(9),
            layout: 1,
        },
    };
    let mut writer = Writer::new();
    event.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = HostEvent::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded, event);
}

#[test]
fn cooperative_vector_conversion_commands_round_trip_all_fields() {
    let conversion = lampas_model::vulkan::CooperativeVectorConversion {
        source: BufferSlice {
            buffer: ObjectId::from_raw(3),
            offset: 64,
        },
        source_size: 4096,
        destination: BufferSlice {
            buffer: ObjectId::from_raw(4),
            offset: 128,
        },
        destination_size: 8192,
        source_component_type: 0,
        destination_component_type: 1_000_491_002,
        num_rows: 16,
        num_columns: 32,
        source_layout: 0,
        source_stride: 64,
        destination_layout: 2,
        destination_stride: 0,
    };
    let mut writer = Writer::new();
    writer.u8(tag::CONVERT_COOPERATIVE_VECTOR_MATRIX);
    writer.count(1).unwrap();
    lampas_model::vulkan::command::put_cooperative_vector_conversion(&mut writer, &conversion);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::ConvertCooperativeVectorMatrix { conversions } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(conversions, &vec![conversion]);
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "ConvertCooperativeVectorMatrix(1 conversions)"
    );
}

#[test]
fn cuda_and_cu_launch_commands_round_trip_and_report_actions() {
    let decode = |bytes: Vec<u8>| {
        let mut reader = Reader::new(&bytes);
        let command = Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        command
    };
    for (tag, name) in [
        (tag::CUDA_LAUNCH_KERNEL, "CudaLaunchKernel"),
        (tag::CU_LAUNCH_KERNEL, "CuLaunchKernel"),
    ] {
        let mut writer = Writer::new();
        writer.u8(tag);
        writer.u32(9);
        for value in [2u32, 1, 1, 32, 4, 1] {
            writer.u32(value);
        }
        writer.u32(1024);
        writer.count(2).unwrap();
        writer.count(8).unwrap();
        writer.bytes(&0x1122_3344_5566_7788u64.to_le_bytes());
        writer.count(4).unwrap();
        writer.bytes(&7u32.to_le_bytes());
        writer.bool(false);
        writer.count(1).unwrap();
        writer.u32(21);
        let command = decode(writer.finish());
        let Command::CudaLaunchKernel {
            function,
            grid,
            block,
            shared_mem_bytes,
            params,
            extras,
            resources,
        } = &command
        else {
            if name == "CudaLaunchKernel" {
                panic!("expected CUDA launch command, got {command:?}");
            }
            let Command::CuLaunchKernel {
                function,
                grid,
                block,
                shared_mem_bytes,
                params,
                extras,
                resources,
            } = &command
            else {
                panic!("expected CU launch command, got {command:?}");
            };
            assert_eq!(function, &ObjectId::from_raw(9));
            assert_eq!(grid, &[2, 1, 1]);
            assert_eq!(block, &[32, 4, 1]);
            assert_eq!(*shared_mem_bytes, 1024);
            assert_eq!(params.len(), 2);
            assert_eq!(params[0], 0x1122_3344_5566_7788u64.to_le_bytes());
            assert_eq!(params[1], 7u32.to_le_bytes());
            assert!(extras.is_none());
            assert_eq!(resources, &vec![ObjectId::from_raw(21)]);
            assert!(command.is_action());
            assert!(
                command.to_string().starts_with(
                    "CuLaunchKernel(#9, grid 2x1x1, block 32x4x1, 2 params, 1 buffers)"
                )
            );
            assert!(command.deep_bytes() > std::mem::size_of::<Command>() as u64);
            continue;
        };
        assert_eq!(function, &ObjectId::from_raw(9));
        assert_eq!(grid, &[2, 1, 1]);
        assert_eq!(block, &[32, 4, 1]);
        assert_eq!(*shared_mem_bytes, 1024);
        assert_eq!(params.len(), 2);
        assert_eq!(params[0], 0x1122_3344_5566_7788u64.to_le_bytes());
        assert_eq!(params[1], 7u32.to_le_bytes());
        assert!(extras.is_none());
        assert_eq!(resources, &vec![ObjectId::from_raw(21)]);
        assert!(command.is_action());
        assert_eq!(
            command.to_string(),
            "CudaLaunchKernel(#9, grid 2x1x1, block 32x4x1, 2 params, 1 buffers)"
        );
        assert!(command.deep_bytes() > std::mem::size_of::<Command>() as u64);
    }
}

#[test]
fn memory_indirect_decompression_and_intel_marker_commands_round_trip() {
    let decode = |bytes: Vec<u8>| {
        let mut reader = Reader::new(&bytes);
        let command = Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        command
    };
    let slice = |buffer: u32, offset: u64| BufferSlice {
        buffer: ObjectId::from_raw(buffer),
        offset,
    };

    let mut writer = Writer::new();
    writer.u8(tag::COPY_MEMORY_INDIRECT);
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &slice(3, 32));
    writer.u32(2);
    writer.u64(32);
    writer.u32(1);
    writer.u32(4);
    lampas_model::vulkan::command::put_optional_u64(&mut writer, Some(64));
    let command = decode(writer.finish());
    let Command::CopyMemoryIndirect {
        commands,
        copy_count,
        stride,
        source_flags,
        destination_flags,
        range_size,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*commands, slice(3, 32));
    assert_eq!((*copy_count, *stride), (2, 32));
    assert_eq!((*source_flags, *destination_flags), (1, 4));
    assert_eq!(*range_size, Some(64));
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "CopyMemoryIndirect(2 copies, stride 32, flags 0x1/0x4, range Some(64))"
    );

    let layers = vec![SubresourceLayers {
        aspect: 1,
        mip_level: 2,
        base_array_layer: 3,
        layer_count: 1,
    }];
    let mut writer = Writer::new();
    writer.u8(tag::COPY_MEMORY_TO_IMAGE_INDIRECT);
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &slice(7, 0));
    writer.u32(1);
    writer.u64(64);
    writer.u32(1);
    lampas_model::vulkan::command::put_optional_u64(&mut writer, None);
    lampas_model::vulkan::command::put_object(&mut writer, ObjectId::from_raw(18));
    writer.u32(6);
    writer.count(layers.len()).unwrap();
    for layer in &layers {
        lampas_model::vulkan::command::put_layers(&mut writer, layer);
    }
    let command = decode(writer.finish());
    let Command::CopyMemoryToImageIndirect {
        commands,
        copy_count,
        stride,
        source_flags,
        range_size,
        image,
        image_layout,
        subresources,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*commands, slice(7, 0));
    assert_eq!((*copy_count, *stride, *source_flags), (1, 64, 1));
    assert_eq!(*range_size, None);
    assert_eq!(*image, ObjectId::from_raw(18));
    assert_eq!(*image_layout, 6);
    assert_eq!(subresources.len(), 1);
    assert_eq!(subresources[0].aspect, 1);
    assert_eq!(subresources[0].mip_level, 2);
    assert_eq!(subresources[0].base_array_layer, 3);
    assert_eq!(subresources[0].layer_count, 1);
    assert!(command.is_action());

    let regions = vec![lampas_model::vulkan::MemoryDecompressionRegion {
        source: slice(4, 8),
        destination: slice(5, 16),
        compressed_size: 388,
        decompressed_size: 256,
        method: 1,
    }];
    let mut writer = Writer::new();
    writer.u8(tag::DECOMPRESS_MEMORY);
    writer.count(regions.len()).unwrap();
    for region in &regions {
        lampas_model::vulkan::command::put_memory_decompression_region(&mut writer, region);
    }
    let command = decode(writer.finish());
    let Command::DecompressMemory { regions: decoded } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].source, slice(4, 8));
    assert_eq!(decoded[0].destination, slice(5, 16));
    assert_eq!(
        (decoded[0].compressed_size, decoded[0].decompressed_size),
        (388, 256)
    );
    assert_eq!(decoded[0].method, 1);
    assert!(command.is_action());
    assert_eq!(command.to_string(), "DecompressMemory(1 regions)");

    let mut writer = Writer::new();
    writer.u8(tag::DECOMPRESS_MEMORY_INDIRECT);
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &slice(8, 0));
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &slice(9, 4));
    writer.u32(48);
    lampas_model::vulkan::command::put_optional_u64(&mut writer, Some(1));
    lampas_model::vulkan::command::put_optional_u32(&mut writer, Some(4));
    let command = decode(writer.finish());
    let Command::DecompressMemoryIndirect {
        commands,
        count,
        stride,
        method,
        max_count,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*commands, slice(8, 0));
    assert_eq!(*count, slice(9, 4));
    assert_eq!(*stride, 48);
    assert_eq!((*method, *max_count), (Some(1), Some(4)));
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "DecompressMemoryIndirect(stride 48, method Some(1), max Some(4))"
    );

    let mut writer = Writer::new();
    writer.u8(tag::SET_PERFORMANCE_MARKER_INTEL);
    writer.u64(0x1234);
    let command = decode(writer.finish());
    assert!(!command.is_action());
    assert_eq!(command.to_string(), "SetPerformanceMarkerINTEL(0x1234)");
    let mut writer = Writer::new();
    writer.u8(tag::SET_PERFORMANCE_OVERRIDE_INTEL);
    writer.u32(1);
    writer.bool(true);
    writer.u64(9);
    let command = decode(writer.finish());
    assert_eq!(
        command.to_string(),
        "SetPerformanceOverrideINTEL(type 1, enable true, parameter 0x9)"
    );
    let mut writer = Writer::new();
    writer.u8(tag::SET_PERFORMANCE_STREAM_MARKER_INTEL);
    writer.u32(7);
    let command = decode(writer.finish());
    assert_eq!(command.to_string(), "SetPerformanceStreamMarkerINTEL(0x7)");
}

#[test]
fn vendor_commands_round_trip_all_fields() {
    let mut writer = Writer::new();
    writer.u8(tag::SET_CHECKPOINT);
    writer.u64(0x7ff0_1234_5678);
    writer.u8(tag::BIND_INVOCATION_MASK);
    lampas_model::vulkan::command::put_object(&mut writer, ObjectId::from_raw(17));
    writer.u32(4);
    writer.u8(tag::DRAW_CLUSTER);
    writer.u32(2);
    writer.u32(3);
    writer.u32(4);
    writer.u8(tag::DRAW_CLUSTER_INDIRECT);
    lampas_model::vulkan::command::put_object(&mut writer, ObjectId::from_raw(18));
    writer.u64(96);
    writer.u8(tag::SUBPASS_SHADING);
    writer.u8(tag::BEGIN_PER_TILE_EXECUTION);
    writer.u8(tag::END_PER_TILE_EXECUTION);
    writer.u8(tag::DISPATCH_TILE);
    writer.u8(tag::BIND_TILE_MEMORY);
    lampas_model::codec::put_option_u32(&mut writer, Some(19));
    writer.u8(tag::BIND_TILE_MEMORY);
    lampas_model::codec::put_option_u32(&mut writer, None);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);

    let checkpoint = Command::decode(&mut reader).unwrap();
    assert!(matches!(checkpoint, Command::SetCheckpoint { marker } if marker == 0x7ff0_1234_5678));
    assert_eq!(checkpoint.to_string(), "SetCheckpointNV(0x7ff012345678)");
    let mask = Command::decode(&mut reader).unwrap();
    assert!(matches!(
        mask,
        Command::BindInvocationMask { view, layout }
            if view == ObjectId::from_raw(17) && layout == 4
    ));
    assert_eq!(
        mask.to_string(),
        "BindInvocationMaskHUAWEI(view #17, layout 4)"
    );
    let cluster = Command::decode(&mut reader).unwrap();
    assert!(matches!(cluster, Command::DrawCluster { group_count } if group_count == [2, 3, 4]));
    assert!(cluster.is_action());
    assert_eq!(cluster.to_string(), "DrawClusterHUAWEI(2 x 3 x 4)");
    let cluster_indirect = Command::decode(&mut reader).unwrap();
    assert!(matches!(
        cluster_indirect,
        Command::DrawClusterIndirect { buffer, offset }
            if buffer == ObjectId::from_raw(18) && offset == 96
    ));
    assert!(cluster_indirect.is_action());
    assert_eq!(
        cluster_indirect.to_string(),
        "DrawClusterIndirectHUAWEI(#18, 96)"
    );
    let subpass = Command::decode(&mut reader).unwrap();
    assert!(matches!(subpass, Command::SubpassShading));
    assert!(subpass.is_action());
    assert_eq!(subpass.to_string(), "SubpassShadingHUAWEI");
    assert!(matches!(
        Command::decode(&mut reader).unwrap(),
        Command::BeginPerTileExecution
    ));
    assert!(matches!(
        Command::decode(&mut reader).unwrap(),
        Command::EndPerTileExecution
    ));
    let tile = Command::decode(&mut reader).unwrap();
    assert!(matches!(tile, Command::DispatchTile));
    assert!(tile.is_action());
    assert_eq!(tile.to_string(), "DispatchTileQCOM");
    let bound = Command::decode(&mut reader).unwrap();
    assert!(matches!(
        bound,
        Command::BindTileMemory { memory } if memory == Some(ObjectId::from_raw(19))
    ));
    assert_eq!(bound.to_string(), "BindTileMemoryQCOM(#19)");
    let unbound = Command::decode(&mut reader).unwrap();
    assert!(matches!(unbound, Command::BindTileMemory { memory: None }));
    assert_eq!(unbound.to_string(), "BindTileMemoryQCOM(unbind)");
    reader.finish().unwrap();
}

#[test]
fn begin_rendering_round_trips_tile_shading() {
    let tile = Some(lampas_model::vulkan::RenderPassTileShading {
        flags: 3,
        apron: [16, 8],
    });
    let mut writer = Writer::new();
    writer.u8(tag::BEGIN_RENDERING);
    writer.u32(0);
    writer.u32(1);
    lampas_model::vulkan::command::put_rect(
        &mut writer,
        &Rect {
            offset: [1, 2],
            extent: [64, 32],
        },
    );
    writer.u32(0);
    writer.count(0).unwrap();
    lampas_model::vulkan::command::put_optional_attachment(&mut writer, &None);
    lampas_model::vulkan::command::put_optional_attachment(&mut writer, &None);
    lampas_model::vulkan::command::put_optional_shading_rate(&mut writer, &None);
    lampas_model::vulkan::command::put_optional_rate(&mut writer, &None);
    lampas_model::vulkan::command::put_optional_tile_shading(&mut writer, &tile);
    let multisampled = lampas_model::vulkan::MultisampledRenderToSingleSampled {
        enabled: true,
        rasterization_samples: 4,
    };
    writer.bool(true);
    multisampled.encode(&mut writer);
    put_device_group_render_pass(&mut writer, &None).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert!(matches!(
        command,
        Command::BeginRendering {
            area: Rect {
                offset: [1, 2],
                extent: [64, 32]
            },
            tile_shading: Some(lampas_model::vulkan::RenderPassTileShading {
                flags: 3,
                apron: [16, 8]
            }),
            multisampled_render_to_single_sampled: Some(samples),
            ..
        } if samples == multisampled
    ));
    assert!(
        command
            .to_string()
            .contains("msaaToSingle enabled=true samples=4")
    );
}

#[test]
fn cluster_and_partitioned_acceleration_commands_round_trip_and_report_layouts() {
    use lampas_model::vulkan::acceleration::{
        AddressPatch, CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE,
        CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS, ClusterBuild, ExecutionLayout, PartitionedBuild,
        ResourceRange,
    };
    let decode = |bytes: Vec<u8>| {
        let mut reader = Reader::new(&bytes);
        let command = Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        command
    };
    let build = ClusterBuild {
        max_acceleration_structure_count: 4,
        flags: 0x20,
        op_type: CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE,
        op_mode: CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS,
        input: lampas_model::vulkan::ClusterInput::TriangleCluster {
            vertex_format: 37,
            max_geometry_index_value: 8,
            max_cluster_unique_geometry_count: 4,
            max_cluster_triangle_count: 64,
            max_cluster_vertex_count: 64,
            max_total_triangle_count: 256,
            max_total_vertex_count: 256,
            min_position_truncate_bit_count: 0,
        },
        dst_implicit: None,
        scratch: BufferSlice {
            buffer: ObjectId::from_raw(8),
            offset: 0,
        },
        dst_addresses: region(9),
        dst_sizes: region(10),
        src_infos: region(11),
        src_infos_count: Some(BufferSlice {
            buffer: ObjectId::from_raw(12),
            offset: 4,
        }),
        address_resolution_flags: 0,
    };
    let mut writer = Writer::new();
    writer.u8(tag::BUILD_CLUSTER_ACCELERATION_STRUCTURE);
    build.encode(&mut writer).unwrap();
    let command = decode(writer.finish());
    let Command::BuildClusterAccelerationStructure { build: decoded } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(decoded.clone(), build);
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "BuildClusterAccelerationStructure(build triangle cluster template, explicit destinations, count 4, 128 ranges)"
    );

    let partition = PartitionedBuild {
        flags: 0,
        instance_count: 12,
        max_instance_per_partition_count: 4,
        partition_count: 3,
        max_instance_in_global_partition_count: 2,
        enable_partition_translation: true,
        source: None,
        destination: BufferSlice {
            buffer: ObjectId::from_raw(13),
            offset: 256,
        },
        scratch: BufferSlice {
            buffer: ObjectId::from_raw(14),
            offset: 0,
        },
        src_infos: BufferSlice {
            buffer: ObjectId::from_raw(15),
            offset: 0,
        },
        src_infos_count: BufferSlice {
            buffer: ObjectId::from_raw(16),
            offset: 0,
        },
    };
    let mut writer = Writer::new();
    writer.u8(tag::BUILD_PARTITIONED_ACCELERATION_STRUCTURES);
    partition.encode(&mut writer).unwrap();
    let command = decode(writer.finish());
    let Command::BuildPartitionedAccelerationStructures { build: decoded } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(decoded.clone(), partition);
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "BuildPartitionedAccelerationStructures(12 instances, 3 partitions, 2 global)"
    );

    let layout = ExecutionLayout {
        ranges: vec![
            ResourceRange::read(ObjectId::from_raw(11), 8, 64),
            ResourceRange::write(ObjectId::from_raw(13), 256, 512),
        ],
        patches: vec![
            AddressPatch {
                buffer: ObjectId::from_raw(11),
                offset: 16,
            },
            AddressPatch {
                buffer: ObjectId::from_raw(15),
                offset: 8,
            },
        ],
    };
    let mut writer = Writer::new();
    lampas_model::vulkan::acceleration::put_execution_layout(&mut writer, &layout).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = lampas_model::vulkan::acceleration::get_execution_layout(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded, layout);
}

#[test]
fn tensors_and_cuda_extras_round_trip_through_command_encoding() {
    use lampas_model::vulkan::command::{
        put_cuda_extras, put_dependency, put_object, put_tensor_barrier, put_tensor_copy,
    };
    use lampas_model::vulkan::{CudaExtras, EventDependency, TensorBarrier, TensorCopy};
    let decode = |bytes: Vec<u8>| {
        let mut reader = Reader::new(&bytes);
        let command = Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        command
    };

    let region = TensorCopy {
        source_offset: vec![1, 2, 3],
        destination_offset: vec![4, 5, 6],
        extent: vec![7, 8, 9],
    };
    let mut writer = Writer::new();
    writer.u8(tag::COPY_TENSOR);
    put_object(&mut writer, ObjectId::from_raw(5));
    put_object(&mut writer, ObjectId::from_raw(6));
    writer.count(1).unwrap();
    put_tensor_copy(&mut writer, &region).unwrap();
    let command = decode(writer.finish());
    let Command::CopyTensor {
        source,
        destination,
        regions,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*source, ObjectId::from_raw(5));
    assert_eq!(*destination, ObjectId::from_raw(6));
    assert_eq!(regions, &vec![region]);
    assert!(command.is_action());
    assert_eq!(command.to_string(), "CopyTensor(#5, #6, 1 regions)");
    assert!(command.deep_bytes() > std::mem::size_of::<Command>() as u64);

    let bad = TensorCopy {
        source_offset: vec![1],
        destination_offset: Vec::new(),
        extent: vec![1],
    };
    assert!(matches!(
        put_tensor_copy(&mut Writer::new(), &bad),
        Err(Error::OutOfRange {
            kind: "tensor copy dimension count",
            ..
        })
    ));
    let mut huge = Writer::new();
    huge.u8(tag::COPY_TENSOR);
    put_object(&mut huge, ObjectId::from_raw(5));
    put_object(&mut huge, ObjectId::from_raw(6));
    huge.count(1).unwrap();
    huge.count(65).unwrap();
    assert!(matches!(
        Command::decode(&mut Reader::new(&huge.finish())),
        Err(Error::OutOfRange {
            kind: "tensor copy dimension count",
            value: 65,
            limit: 64
        })
    ));

    let barrier = TensorBarrier {
        tensor: Some(ObjectId::from_raw(14)),
        source_stage: 0x10,
        source_access: 0x20,
        destination_stage: 0x40,
        destination_access: 0x80,
        source_queue_family: 1,
        destination_queue_family: 2,
    };
    let mut writer = Writer::new();
    writer.u8(tag::BARRIER);
    writer.u32(0);
    writer.u8(1);
    for _ in 0..3 {
        writer.count(0).unwrap();
    }
    writer.count(1).unwrap();
    put_tensor_barrier(&mut writer, &barrier);
    let command = decode(writer.finish());
    let Command::Barrier {
        sync2,
        tensor_barriers,
        ..
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert!(*sync2);
    assert_eq!(tensor_barriers, &vec![barrier]);
    assert_eq!(
        command.to_string(),
        "PipelineBarrier(0 buffers, 0 images, 0 memory, 1 tensors)"
    );

    let dependency = EventDependency {
        dependency_flags: 3,
        source_stage: 0,
        destination_stage: 0,
        memory_barriers: Vec::new(),
        buffer_barriers: Vec::new(),
        image_barriers: Vec::new(),
        tensor_barriers: vec![barrier],
    };
    let mut writer = Writer::new();
    writer.u8(tag::SET_EVENT);
    put_object(&mut writer, ObjectId::from_raw(22));
    writer.bool(true);
    writer.bool(true);
    put_dependency(&mut writer, &dependency).unwrap();
    let command = decode(writer.finish());
    let Command::SetEvent {
        event,
        dependency: decoded,
        sync2,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*event, ObjectId::from_raw(22));
    assert!(*sync2);
    assert_eq!(
        decoded
            .as_ref()
            .expect("dependency present")
            .tensor_barriers,
        dependency.tensor_barriers
    );

    let mut writer = Writer::new();
    writer.u8(tag::CUDA_LAUNCH_KERNEL);
    put_object(&mut writer, ObjectId::from_raw(9));
    for value in [2u32, 1, 1, 32, 4, 1] {
        writer.u32(value);
    }
    writer.u32(1024);
    writer.count(0).unwrap();
    let extras = CudaExtras {
        count: 5,
        params: vec![1, 2, 3, 4],
    };
    put_cuda_extras(&mut writer, Some(&extras)).unwrap();
    writer.count(1).unwrap();
    put_object(&mut writer, ObjectId::from_raw(21));
    let command = decode(writer.finish());
    let Command::CudaLaunchKernel {
        extras: decoded,
        resources,
        ..
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(decoded.as_ref(), Some(&extras));
    assert_eq!(resources, &vec![ObjectId::from_raw(21)]);
    assert!(command.is_action());
    assert!(command.to_string().contains("extras 4"));
    assert!(command.deep_bytes() > std::mem::size_of::<Command>() as u64);
}

#[test]
fn data_graph_dispatch_round_trips() {
    use lampas_model::vulkan::DataGraphOpticalFlowDispatch;
    use lampas_model::vulkan::command::{put_object, tag};
    let mut writer = Writer::new();
    writer.u8(tag::DATA_GRAPH_DISPATCH);
    put_object(&mut writer, ObjectId::from_raw(17));
    writer.u64(0x2);
    writer.bool(true);
    DataGraphOpticalFlowDispatch {
        flags: 0x8,
        mean_flow_l1_norm_hint: 12,
    }
    .encode(&mut writer);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::DataGraphDispatch {
        session,
        flags,
        optical_flow,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*session, ObjectId::from_raw(17));
    assert_eq!(*flags, 0x2);
    assert_eq!(
        *optical_flow,
        Some(DataGraphOpticalFlowDispatch {
            flags: 0x8,
            mean_flow_l1_norm_hint: 12,
        })
    );
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "DataGraphDispatch(#17, flags 0x2, optical flow flags 0x8 hint 12)"
    );
}

#[test]
fn execution_graph_commands_round_trip_all_variants() {
    use lampas_model::vulkan::GraphDispatchInfo;
    use lampas_model::vulkan::command::{put_buffer_slice, put_object, tag};
    let slice = |buffer: u32, offset: u64| BufferSlice {
        buffer: ObjectId::from_raw(buffer),
        offset,
    };
    let decode = |writer: Writer| {
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        let command = Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        command
    };
    let mut writer = Writer::new();
    writer.u8(tag::INITIALIZE_GRAPH_SCRATCH_MEMORY);
    put_object(&mut writer, ObjectId::from_raw(9));
    put_buffer_slice(&mut writer, &slice(4, 64));
    writer.u64(256);
    let command = decode(writer);
    let Command::InitializeGraphScratchMemory {
        pipeline,
        scratch,
        scratch_size,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*pipeline, ObjectId::from_raw(9));
    assert_eq!(*scratch, slice(4, 64));
    assert_eq!(*scratch_size, 256);
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "InitializeGraphScratchMemory(#9, #4+64, size 256)"
    );

    let infos = vec![
        GraphDispatchInfo {
            node_index: 7,
            payload_stride: 16,
            payloads: vec![vec![1; 16], vec![2; 16]],
        },
        GraphDispatchInfo {
            node_index: 11,
            payload_stride: 0,
            payloads: Vec::new(),
        },
    ];
    let mut writer = Writer::new();
    writer.u8(tag::DISPATCH_GRAPH);
    put_buffer_slice(&mut writer, &slice(5, 0));
    writer.u64(512);
    writer.count(infos.len()).unwrap();
    for info in &infos {
        info.encode(&mut writer).unwrap();
    }
    let command = decode(writer);
    let Command::DispatchGraph {
        scratch,
        scratch_size,
        infos: decoded_infos,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*scratch, slice(5, 0));
    assert_eq!(*scratch_size, 512);
    assert_eq!(*decoded_infos, infos);
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "DispatchGraph(#5+0, size 512, 2 infos)"
    );
    assert!(command.deep_bytes() > std::mem::size_of::<Command>() as u64);

    let mut writer = Writer::new();
    writer.u8(tag::DISPATCH_GRAPH_INDIRECT);
    put_buffer_slice(&mut writer, &slice(6, 8));
    writer.u64(1024);
    writer.u32(3);
    put_buffer_slice(&mut writer, &slice(7, 16));
    writer.u64(32);
    let command = decode(writer);
    let Command::DispatchGraphIndirect {
        scratch,
        scratch_size,
        count,
        infos,
        stride,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*scratch, slice(6, 8));
    assert_eq!(*scratch_size, 1024);
    assert_eq!(*count, 3);
    assert_eq!(*infos, slice(7, 16));
    assert_eq!(*stride, 32);
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "DispatchGraphIndirect(#6+8, size 1024, 3 infos at #7+16 stride 32)"
    );

    let mut writer = Writer::new();
    writer.u8(tag::DISPATCH_GRAPH_INDIRECT_COUNT);
    put_buffer_slice(&mut writer, &slice(8, 32));
    writer.u64(2048);
    put_buffer_slice(&mut writer, &slice(10, 48));
    let command = decode(writer);
    let Command::DispatchGraphIndirectCount {
        scratch,
        scratch_size,
        count_info,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*scratch, slice(8, 32));
    assert_eq!(*scratch_size, 2048);
    assert_eq!(*count_info, slice(10, 48));
    assert!(command.is_action());
    assert_eq!(
        command.to_string(),
        "DispatchGraphIndirectCount(#8+32, size 2048, count info #10+48)"
    );
}

#[test]
fn begin_custom_resolve_decodes_and_labels() {
    let bytes = vec![tag::BEGIN_CUSTOM_RESOLVE];
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert!(matches!(command, Command::BeginCustomResolve));
    assert_eq!(command.to_string(), "BeginCustomResolve");
}

#[test]
fn push_constant_bank_and_shader_instrumentation_commands_decode() {
    let mut writer = Writer::new();
    writer.u8(tag::BEGIN_SHADER_INSTRUMENTATION);
    writer.u32(42);
    writer.u8(tag::END_SHADER_INSTRUMENTATION);
    writer.u8(tag::PUSH_CONSTANTS);
    writer.u32(9);
    writer.u32(0x10);
    writer.u32(4);
    writer.count(4).unwrap();
    writer.bytes(&[1, 2, 3, 4]);
    writer.u32(5);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    match Command::decode(&mut reader).unwrap() {
        Command::BeginShaderInstrumentation { instrumentation } => {
            assert_eq!(instrumentation, ObjectId::from_raw(42));
        }
        command => panic!("unexpected command {command:?}"),
    }
    assert!(matches!(
        Command::decode(&mut reader).unwrap(),
        Command::EndShaderInstrumentation
    ));
    match Command::decode(&mut reader).unwrap() {
        Command::PushConstants {
            layout,
            stages,
            offset,
            bank,
            data,
        } => {
            assert_eq!(layout, ObjectId::from_raw(9));
            assert_eq!(stages, 0x10);
            assert_eq!(offset, 4);
            assert_eq!(bank, 5);
            assert_eq!(data, [1, 2, 3, 4]);
        }
        command => panic!("unexpected command {command:?}"),
    }
    reader.finish().unwrap();
}

#[test]
fn trace_rays_nv_round_trips_sbt_regions_and_reports_dispatch() {
    let mut writer = Writer::new();
    writer.u8(tag::TRACE_RAYS_NV);
    for index in 1..=4 {
        lampas_model::vulkan::command::put_sbt_region(&mut writer, &region(index));
    }
    writer.u32(8);
    writer.u32(4);
    writer.u32(1);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::TraceRaysNv {
        raygen,
        miss,
        hit,
        callable,
        width,
        height,
        depth,
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*raygen, region(1));
    assert_eq!(*miss, region(2));
    assert_eq!(*hit, region(3));
    assert_eq!(*callable, region(4));
    assert_eq!((*width, *height, *depth), (8, 4, 1));
    assert!(command.is_action());
    assert_eq!(
        command.sbt_regions().unwrap()[3].buffer,
        ObjectId::from_raw(4)
    );
    assert_eq!(command.to_string(), "TraceRays(8, 4, 1, raygen #1)");
}

#[test]
fn khr_opacity_micromap_geometries_round_trip() {
    let build = AccelerationStructureBuild {
        destination: ObjectId::from_raw(61),
        source: None,
        ty: 1,
        flags: 1,
        mode: 0,
        geometries: vec![
            BuildGeometry::Triangles {
                flags: 0,
                vertex: BufferSlice {
                    buffer: ObjectId::from_raw(62),
                    offset: 0,
                },
                vertex_format: 106,
                vertex_stride: 12,
                max_vertex: 2,
                index: None,
                index_type: 1_000_165_000,
                transform: None,
                micromap: Some(MicromapGeometry {
                    micromap: ObjectId::from_raw(63),
                    index_type: 1,
                    index_buffer: Some(BufferSlice {
                        buffer: ObjectId::from_raw(64),
                        offset: 4,
                    }),
                    index_stride: 4,
                    base_triangle: 9,
                    usage_counts: Vec::new(),
                    khr: true,
                }),
            },
            BuildGeometry::Micromap {
                flags: 0,
                usage_counts: vec![MicromapUsageCount {
                    format: 1,
                    count: 1,
                    subdivision_level: 0,
                }],
                data: BufferSlice {
                    buffer: ObjectId::from_raw(65),
                    offset: 0,
                },
                triangle_array: BufferSlice {
                    buffer: ObjectId::from_raw(66),
                    offset: 8,
                },
                triangle_stride: 8,
            },
        ],
        ranges: BuildRanges::Direct(vec![BuildRange::default(), BuildRange::default()]),
        scratch: BufferSlice {
            buffer: ObjectId::from_raw(67),
            offset: 0,
        },
    };
    let mut writer = Writer::new();
    writer.u8(tag::BUILD_ACCELERATION_STRUCTURES);
    writer.count(1).unwrap();
    writer.u32(build.destination.raw());
    writer.bool(false);
    writer.u32(build.ty);
    writer.u32(build.flags);
    writer.u32(build.mode);
    writer.count(build.geometries.len()).unwrap();
    for geometry in &build.geometries {
        lampas_model::vulkan::command::put_geometry(&mut writer, geometry).unwrap();
    }
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &build.scratch);
    lampas_model::vulkan::command::put_build_ranges(&mut writer, &build.ranges).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::BuildAccelerationStructures { builds } = command else {
        panic!("unexpected command {command:?}");
    };
    let decoded = &builds[0];
    assert_eq!(decoded.geometries.len(), 2);
    let BuildGeometry::Triangles { micromap, .. } = &decoded.geometries[0] else {
        panic!("expected triangles geometry");
    };
    let micromap = micromap.as_ref().expect("KHR micromap survives");
    assert_eq!(micromap.micromap, ObjectId::from_raw(63));
    assert!(micromap.khr);
    assert_eq!(micromap.base_triangle, 9);
    assert_eq!(
        micromap.index_buffer,
        Some(BufferSlice {
            buffer: ObjectId::from_raw(64),
            offset: 4,
        })
    );
    let BuildGeometry::Micromap {
        flags,
        usage_counts,
        data,
        triangle_array,
        triangle_stride,
    } = &decoded.geometries[1]
    else {
        panic!("expected micromap geometry");
    };
    assert_eq!(*flags, 0);
    assert_eq!(usage_counts[0].count, 1);
    assert_eq!(
        *data,
        BufferSlice {
            buffer: ObjectId::from_raw(65),
            offset: 0,
        }
    );
    assert_eq!(
        *triangle_array,
        BufferSlice {
            buffer: ObjectId::from_raw(66),
            offset: 8,
        }
    );
    assert_eq!(*triangle_stride, 8);
}

#[test]
fn linear_swept_sphere_geometries_round_trip() {
    let build = AccelerationStructureBuild {
        destination: ObjectId::from_raw(61),
        source: None,
        ty: 1,
        flags: 1,
        mode: 0,
        geometries: vec![
            BuildGeometry::Spheres {
                flags: 2,
                vertex: BufferSlice {
                    buffer: ObjectId::from_raw(62),
                    offset: 12,
                },
                vertex_format: 106,
                vertex_stride: 16,
                radius: BufferSlice {
                    buffer: ObjectId::from_raw(63),
                    offset: 4,
                },
                radius_format: 100,
                radius_stride: 8,
                index: Some(BufferSlice {
                    buffer: ObjectId::from_raw(64),
                    offset: 2,
                }),
                index_type: 0,
                index_stride: 4,
            },
            BuildGeometry::LinearSweptSpheres {
                flags: 4,
                vertex: BufferSlice {
                    buffer: ObjectId::from_raw(65),
                    offset: 0,
                },
                vertex_format: 106,
                vertex_stride: 12,
                radius: BufferSlice {
                    buffer: ObjectId::from_raw(66),
                    offset: 0,
                },
                radius_format: 100,
                radius_stride: 4,
                index: None,
                index_type: 1_000_165_000,
                index_stride: 0,
                indexing_mode: 1,
                end_caps_mode: 0,
            },
        ],
        ranges: BuildRanges::Direct(vec![BuildRange::default(), BuildRange::default()]),
        scratch: BufferSlice {
            buffer: ObjectId::from_raw(67),
            offset: 0,
        },
    };
    let mut writer = Writer::new();
    writer.u8(tag::BUILD_ACCELERATION_STRUCTURES);
    writer.count(1).unwrap();
    writer.u32(build.destination.raw());
    writer.bool(false);
    writer.u32(build.ty);
    writer.u32(build.flags);
    writer.u32(build.mode);
    writer.count(build.geometries.len()).unwrap();
    for geometry in &build.geometries {
        lampas_model::vulkan::command::put_geometry(&mut writer, geometry).unwrap();
    }
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &build.scratch);
    lampas_model::vulkan::command::put_build_ranges(&mut writer, &build.ranges).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::BuildAccelerationStructures { builds } = command else {
        panic!("unexpected command {command:?}");
    };
    let decoded = &builds[0].geometries;
    let BuildGeometry::Spheres {
        flags,
        vertex,
        vertex_format,
        vertex_stride,
        radius,
        radius_format,
        radius_stride,
        index,
        index_type,
        index_stride,
    } = &decoded[0]
    else {
        panic!("expected spheres geometry");
    };
    assert_eq!(*flags, 2);
    assert_eq!(vertex.buffer, ObjectId::from_raw(62));
    assert_eq!(*vertex_stride, 16);
    assert_eq!(radius.buffer, ObjectId::from_raw(63));
    assert_eq!(*radius_format, 100);
    assert_eq!(*radius_stride, 8);
    assert_eq!(index.unwrap().buffer, ObjectId::from_raw(64));
    assert_eq!(*index_type, 0);
    assert_eq!(*index_stride, 4);
    assert_eq!(*vertex_format, 106);
    let BuildGeometry::LinearSweptSpheres {
        flags,
        vertex,
        radius,
        index,
        indexing_mode,
        end_caps_mode,
        index_stride,
        ..
    } = &decoded[1]
    else {
        panic!("expected linear swept spheres geometry");
    };
    assert_eq!(*flags, 4);
    assert_eq!(vertex.buffer, ObjectId::from_raw(65));
    assert_eq!(radius.buffer, ObjectId::from_raw(66));
    assert!(index.is_none());
    assert_eq!(*index_stride, 0);
    assert_eq!(*indexing_mode, 1);
    assert_eq!(*end_caps_mode, 0);
}

#[test]
fn dense_geometry_format_triangles_geometries_round_trip() {
    let max_geometry_index = 1000;
    let build = AccelerationStructureBuild {
        destination: ObjectId::from_raw(61),
        source: None,
        ty: 1,
        flags: 1,
        mode: 0,
        geometries: vec![BuildGeometry::DenseGeometryFormatTriangles {
            flags: 2,
            compressed_data: BufferSlice {
                buffer: ObjectId::from_raw(64),
                offset: 128,
            },
            data_size: 256,
            num_triangles: 4,
            num_vertices: 8,
            max_primitive_index: 102,
            max_geometry_index,
            format: 0,
        }],
        ranges: BuildRanges::Direct(vec![BuildRange::default()]),
        scratch: BufferSlice {
            buffer: ObjectId::from_raw(67),
            offset: 0,
        },
    };
    let mut writer = Writer::new();
    writer.u8(tag::BUILD_ACCELERATION_STRUCTURES);
    writer.count(1).unwrap();
    writer.u32(build.destination.raw());
    writer.bool(false);
    writer.u32(build.ty);
    writer.u32(build.flags);
    writer.u32(build.mode);
    writer.count(build.geometries.len()).unwrap();
    for geometry in &build.geometries {
        lampas_model::vulkan::command::put_geometry(&mut writer, geometry).unwrap();
    }
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &build.scratch);
    lampas_model::vulkan::command::put_build_ranges(&mut writer, &build.ranges).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::BuildAccelerationStructures { builds } = command else {
        panic!("unexpected command {command:?}");
    };
    let BuildGeometry::DenseGeometryFormatTriangles {
        flags,
        compressed_data,
        data_size,
        num_triangles,
        num_vertices,
        max_primitive_index,
        max_geometry_index: decoded_max_geometry_index,
        format,
    } = &builds[0].geometries[0]
    else {
        panic!("expected dense geometry format triangles geometry");
    };
    assert_eq!(*flags, 2);
    assert_eq!(compressed_data.buffer, ObjectId::from_raw(64));
    assert_eq!(compressed_data.offset, 128);
    assert_eq!(*data_size, 256);
    assert_eq!(*num_triangles, 4);
    assert_eq!(*num_vertices, 8);
    assert_eq!(*max_primitive_index, 102);
    assert_eq!(*decoded_max_geometry_index, 1000);
    assert_eq!(*format, 0);
    assert_eq!(builds[0].max_primitive_counts(), vec![4]);
}

#[test]
fn host_acceleration_events_round_trip() {
    use lampas_model::vulkan::HostSerializedStructure;

    let id = |raw| ObjectId::from_raw(raw);
    let kinds = vec![
        HostEventKind::BuildAccelerationStructures {
            builds: vec![HostSerializedStructure {
                destination: id(1),
                data: vec![1, 2, 3],
            }],
        },
        HostEventKind::CopyAccelerationStructure {
            source: id(1),
            destination: id(2),
            mode: 3,
        },
        HostEventKind::CopyAccelerationStructureToMemory {
            source: id(1),
            mode: 4,
            size: 512,
        },
        HostEventKind::CopyMemoryToAccelerationStructure {
            destination: id(2),
            mode: 5,
            data: vec![9, 8, 7, 6],
        },
        HostEventKind::BuildMicromaps {
            micromaps: vec![HostSerializedStructure {
                destination: id(3),
                data: vec![4, 5],
            }],
        },
        HostEventKind::CopyMicromap {
            source: id(3),
            destination: id(4),
            mode: 1,
        },
        HostEventKind::CopyMicromapToMemory {
            source: id(3),
            mode: 2,
            size: 256,
        },
        HostEventKind::CopyMemoryToMicromap {
            destination: id(4),
            mode: 2,
            data: vec![0, 1, 2],
        },
        HostEventKind::WriteAccelerationStructuresProperties {
            structures: vec![id(1), id(2)],
            query_type: 1_000_150_000,
            values: vec![64, 128],
        },
        HostEventKind::WriteMicromapsProperties {
            micromaps: vec![id(3)],
            query_type: 1_000_360_000,
            values: vec![32],
        },
    ];
    for (index, kind) in kinds.into_iter().enumerate() {
        let event = HostEvent {
            sequence: index as u64,
            frame_index: 2,
            kind,
        };
        let mut writer = Writer::new();
        event.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        let decoded = HostEvent::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded, event);
    }
}

#[test]
fn render_pass_end_commands_decode_fragment_density_offsets() {
    use lampas_model::vulkan::{Offset2D, command::put_fragment_density_offsets};

    let offsets = vec![Offset2D { x: -8, y: 4 }, Offset2D { x: 12, y: -16 }];
    let mut writer = Writer::new();
    writer.u8(tag::NEXT_SUBPASS);
    writer.u32(1);
    put_fragment_density_offsets(&mut writer, &offsets).unwrap();
    writer.u8(tag::END_RENDER_PASS);
    put_fragment_density_offsets(&mut writer, &offsets).unwrap();
    writer.u8(tag::END_RENDERING);
    put_fragment_density_offsets(&mut writer, &offsets).unwrap();

    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let next = Command::decode(&mut reader).unwrap();
    let Command::NextSubpass {
        subpass_contents,
        fragment_density_offsets,
    } = &next
    else {
        panic!("expected next subpass");
    };
    assert_eq!(*subpass_contents, 1);
    assert_eq!(fragment_density_offsets, &offsets);
    assert_eq!(next.to_string(), "NextSubpass(1) offsets=-8,4;12,-16");
    let end_pass = Command::decode(&mut reader).unwrap();
    assert!(matches!(
        end_pass,
        Command::EndRenderPass {
            ref fragment_density_offsets
        } if fragment_density_offsets == &offsets
    ));
    assert_eq!(end_pass.to_string(), "EndRenderPass offsets=-8,4;12,-16");
    let end_rendering = Command::decode(&mut reader).unwrap();
    assert!(matches!(
        end_rendering,
        Command::EndRendering {
            ref fragment_density_offsets
        } if fragment_density_offsets == &offsets
    ));
    assert_eq!(
        end_rendering.to_string(),
        "EndRendering offsets=-8,4;12,-16"
    );
    reader.finish().unwrap();
}

#[test]
fn address_command_flags_and_strides_decode_and_label() {
    let mut writer = Writer::new();
    let slice = |writer: &mut Writer, buffer: u32, offset: u64| {
        writer.u32(buffer);
        writer.u64(offset);
    };

    writer.u8(tag::BIND_VERTEX_BUFFERS);
    writer.u32(1);
    writer.count(1).unwrap();
    writer.u32(4);
    writer.u64(64);
    writer.bool(false);
    writer.bool(true);
    writer.u64(24);
    writer.u32(0x4);

    writer.u8(tag::BIND_INDEX_BUFFER);
    writer.u32(5);
    writer.u64(8);
    writer.u32(1);
    writer.bool(true);
    writer.u64(256);
    writer.u32(0x2);

    writer.u8(tag::DRAW_INDIRECT);
    writer.u32(6);
    writer.u64(16);
    writer.u32(3);
    writer.u64(0x1_0000_0000);
    writer.bool(true);
    writer.u32(0x1);

    writer.u8(tag::DRAW_INDIRECT_COUNT);
    writer.u32(7);
    writer.u64(32);
    writer.u32(8);
    writer.u64(40);
    writer.u32(5);
    writer.u64(0x2_0000_0000);
    writer.bool(false);
    writer.u32(0x1);
    writer.u32(0x2);

    writer.u8(tag::DISPATCH_INDIRECT);
    writer.u32(9);
    writer.u64(48);
    writer.u32(0x4);

    writer.u8(tag::DRAW_MESH_TASKS_INDIRECT);
    writer.u32(10);
    writer.u64(56);
    writer.u32(2);
    writer.u64(0x3_0000_0000);
    writer.u32(0x8);

    writer.u8(tag::DRAW_MESH_TASKS_INDIRECT_COUNT);
    writer.u32(11);
    writer.u64(64);
    writer.u32(12);
    writer.u64(72);
    writer.u32(4);
    writer.u64(0x4_0000_0000);
    writer.u32(0x8);
    writer.u32(0x10);

    writer.u8(tag::CONDITIONAL_RENDERING_BEGIN);
    writer.u32(13);
    writer.u64(80);
    writer.u32(1);
    writer.u32(0x4);

    writer.u8(tag::FILL_MEMORY);
    slice(&mut writer, 14, 96);
    writer.u64(128);
    writer.u32(0xdead_beef);
    writer.u32(0x1);

    writer.u8(tag::UPDATE_MEMORY);
    slice(&mut writer, 15, 112);
    writer.count(2).unwrap();
    writer.bytes(&[9, 8]);
    writer.u32(0x2);

    writer.u8(tag::COPY_QUERY_POOL_RESULTS_MEMORY);
    writer.u32(16);
    writer.u32(2);
    writer.u32(3);
    slice(&mut writer, 17, 128);
    writer.u64(16);
    writer.u32(0x4);
    writer.u32(0x8);

    writer.u8(tag::WRITE_MEMORY_MARKER);
    writer.u64(0x100);
    slice(&mut writer, 18, 144);
    writer.u32(0x55);
    writer.u32(0x10);

    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);

    let command = Command::decode(&mut reader).unwrap();
    match command {
        Command::BindVertexBuffers { buffers, .. } => {
            assert_eq!(buffers[0].stride, Some(24));
            assert_eq!(buffers[0].address_flags, 0x4);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::BindIndexBuffer {
            size,
            address_flags,
            ..
        } => {
            assert_eq!(size, Some(256));
            assert_eq!(address_flags, 0x2);
        }
        command => panic!("unexpected command {command:?}"),
    }
    let command = Command::decode(&mut reader).unwrap();
    assert!(command.to_string().contains("stride 4294967296"));
    assert!(command.to_string().contains("addressFlags=0x1"));
    match command {
        Command::DrawIndirect {
            stride,
            address_flags,
            ..
        } => {
            assert_eq!(stride, 0x1_0000_0000);
            assert_eq!(address_flags, 0x1);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::DrawIndirectCount {
            stride,
            address_flags,
            count_address_flags,
            ..
        } => {
            assert_eq!(stride, 0x2_0000_0000);
            assert_eq!(address_flags, 0x1);
            assert_eq!(count_address_flags, 0x2);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::DispatchIndirect { address_flags, .. } => assert_eq!(address_flags, 0x4),
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::DrawMeshTasksIndirect {
            stride,
            address_flags,
            ..
        } => {
            assert_eq!(stride, 0x3_0000_0000);
            assert_eq!(address_flags, 0x8);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::DrawMeshTasksIndirectCount {
            stride,
            address_flags,
            count_address_flags,
            ..
        } => {
            assert_eq!(stride, 0x4_0000_0000);
            assert_eq!(address_flags, 0x8);
            assert_eq!(count_address_flags, 0x10);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::ConditionalRenderingBegin { address_flags, .. } => {
            assert_eq!(address_flags, 0x4);
        }
        command => panic!("unexpected command {command:?}"),
    }
    let command = Command::decode(&mut reader).unwrap();
    assert!(command.to_string().contains("addressFlags=0x1"));
    match command {
        Command::FillMemory {
            size, data, flags, ..
        } => {
            assert_eq!(size, 128);
            assert_eq!(data, 0xdead_beef);
            assert_eq!(flags, 0x1);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::UpdateMemory { data, flags, .. } => {
            assert_eq!(data, vec![9, 8]);
            assert_eq!(flags, 0x2);
        }
        command => panic!("unexpected command {command:?}"),
    }
    match Command::decode(&mut reader).unwrap() {
        Command::CopyQueryPoolResultsMemory {
            stride,
            flags,
            address_flags,
            ..
        } => {
            assert_eq!(stride, 16);
            assert_eq!(flags, 0x4);
            assert_eq!(address_flags, 0x8);
        }
        command => panic!("unexpected command {command:?}"),
    }
    let command = Command::decode(&mut reader).unwrap();
    assert!(command.to_string().contains("addressFlags=0x10"));
    match command {
        Command::WriteMemoryMarker { marker, flags, .. } => {
            assert_eq!(marker, 0x55);
            assert_eq!(flags, 0x10);
        }
        command => panic!("unexpected command {command:?}"),
    }
    reader.finish().unwrap();
}

#[test]
fn begin_render_pass_decodes_device_group_mask_and_render_areas() {
    let mut writer = Writer::new();
    writer.u8(tag::BEGIN_RENDER_PASS);
    writer.u32(3);
    writer.u32(4);
    put_rect(
        &mut writer,
        &Rect {
            offset: [0, 0],
            extent: [32, 16],
        },
    );
    writer.u32(0);
    writer.count(0).unwrap();
    writer.count(0).unwrap();
    writer.count(0).unwrap();
    put_device_group_render_pass(
        &mut writer,
        &Some(DeviceGroupRenderPass {
            device_mask: 0x3,
            render_areas: vec![
                Rect {
                    offset: [0, 0],
                    extent: [16, 16],
                },
                Rect {
                    offset: [16, 0],
                    extent: [16, 16],
                },
            ],
        }),
    )
    .unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    match &command {
        Command::BeginRenderPass {
            framebuffer,
            render_pass,
            device_group,
            ..
        } => {
            assert_eq!(*framebuffer, ObjectId::from_raw(3));
            assert_eq!(*render_pass, ObjectId::from_raw(4));
            assert_eq!(device_group.as_ref().unwrap().device_mask, 0x3);
            assert_eq!(device_group.as_ref().unwrap().render_areas.len(), 2);
        }
        other => panic!("expected begin render pass, got {other:?}"),
    }
    assert!(command.to_string().contains("deviceMask=0x3"));
}

#[test]
fn barriers_preserve_extended_access_flags_and_null_event_dependency() {
    use lampas_model::vulkan::command::{
        put_buffer_barrier, put_image_barrier, put_memory_barrier, put_object, tag,
    };
    use lampas_model::vulkan::{BufferBarrier, ImageBarrier, MemoryBarrier};

    let memory = MemoryBarrier {
        source_stage: 1,
        source_access: 2,
        source_access_3: 0x11,
        destination_stage: 4,
        destination_access: 5,
        destination_access_3: 0x22,
    };
    let buffer = BufferBarrier {
        buffer: Some(ObjectId::from_raw(3)),
        offset: 4,
        size: 8,
        source_stage: 9,
        source_access: 10,
        source_access_3: 0x33,
        destination_stage: 11,
        destination_access: 12,
        destination_access_3: 0x44,
        source_queue_family: 1,
        destination_queue_family: 2,
    };
    let image = ImageBarrier {
        image: Some(ObjectId::from_raw(6)),
        old_layout: 1,
        new_layout: 2,
        range: sample_range(),
        source_stage: 13,
        source_access: 14,
        source_access_3: 0x55,
        destination_stage: 15,
        destination_access: 16,
        destination_access_3: 0x66,
        source_queue_family: 3,
        destination_queue_family: 4,
    };
    let mut writer = Writer::new();
    writer.u8(tag::BARRIER);
    writer.u32(0x20);
    writer.u8(1);
    writer.count(1).unwrap();
    put_memory_barrier(&mut writer, &memory);
    writer.count(1).unwrap();
    put_buffer_barrier(&mut writer, &buffer);
    writer.count(1).unwrap();
    put_image_barrier(&mut writer, &image);
    writer.count(0).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::Barrier {
        dependency_flags,
        memory_barriers,
        buffer_barriers,
        image_barriers,
        ..
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*dependency_flags, 0x20);
    assert_eq!(memory_barriers[0].source_access_3, 0x11);
    assert_eq!(memory_barriers[0].destination_access_3, 0x22);
    assert_eq!(buffer_barriers[0].source_access_3, 0x33);
    assert_eq!(buffer_barriers[0].destination_access_3, 0x44);
    assert_eq!(image_barriers[0].source_access_3, 0x55);
    assert_eq!(image_barriers[0].destination_access_3, 0x66);

    let mut writer = Writer::new();
    writer.u8(tag::SET_EVENT);
    put_object(&mut writer, ObjectId::from_raw(7));
    writer.bool(true);
    writer.bool(false);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::SetEvent {
        sync2, dependency, ..
    } = &command
    else {
        panic!("unexpected command {command:?}");
    };
    assert!(*sync2);
    assert!(dependency.is_none());
}
