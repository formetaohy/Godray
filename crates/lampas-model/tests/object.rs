use lampas_core::ObjectId;
use lampas_core::ObjectKind;
use lampas_core::binary::{Reader, Writer};
use lampas_model::Error;
use lampas_model::vulkan::{
    Buffer, BufferView, CuFunction, CuModule, CudaFunction, CudaModule, DedicatedMemory,
    DescriptorBinding, DescriptorBindingContent, DescriptorBufferLayout, DescriptorContent,
    DescriptorCounts, DescriptorKind, DescriptorSetLayout, ExternalFormatProperties,
    ExternalHandle, ExternalHandleKind, ExternalMemory, Image, ImageCompressionControl, Memory,
    MemoryBinding, MemoryDeviceGroup, Object, OpticalFlowSession, Rect, SamplerYcbcrConversion,
    Tensor, TensorView,
};

fn round_trip_object(object: Object) -> Object {
    let mut writer = Writer::new();
    object.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = Object::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let mut writer = Writer::new();
    decoded.encode(&mut writer).unwrap();
    assert_eq!(writer.finish(), bytes);
    decoded
}

fn sample_image() -> Image {
    Image {
        extent: [16, 8, 1],
        format: 0,
        external_format: Some(0xfeed_1234),
        external_properties: Some(ExternalFormatProperties {
            format: 37,
            format_features: 1,
            ycbcr_model: 2,
            ycbcr_range: 1,
            x_chroma_offset: 0,
            y_chroma_offset: 1,
            components: [0, 1, 2, 3],
        }),
        migration_format: Some(37),
        migration_sampled: true,
        mip_levels: 2,
        array_layers: 3,
        samples: 4,
        usage: 0x10,
        flags: 1,
        tiling: 1,
        image_type: 2,
        sharing_mode: 1,
        queue_families: vec![2, 3],
        view_formats: vec![37, 44],
        stencil_usage: Some(8),
        external_handle_types: 4,
        downsample_factors: Some(0x15),
        optical_flow_usage: Some(0x2),
        tiling_control: Some(2),
        compression: Some(ImageCompressionControl {
            flags: 2,
            plane_count: 2,
            fixed_rate_flags: vec![1 << 7, 0],
        }),
        initial_layout: 5,
        memory: MemoryBinding {
            memory: Some(ObjectId::from_raw(9)),
            offset: 128,
            size: 4096,
        },
        memory_group: Some(MemoryDeviceGroup {
            device_indices: vec![1, 0],
            split_regions: vec![Rect {
                offset: [0, 0],
                extent: [16, 8],
            }],
        }),
        video_profiles: Vec::new(),
    }
}

#[test]
fn objects_round_trip_images_memory_and_descriptor_layouts() {
    let image = sample_image();
    assert!(image.sparse());
    assert!(image.mutable_format());
    let Object::Image(decoded) = round_trip_object(Object::Image(image)) else {
        panic!("expected image object");
    };
    assert_eq!(decoded.extent, [16, 8, 1]);
    assert_eq!(decoded.external_format, Some(0xfeed_1234));
    assert_eq!(
        decoded.memory_group,
        Some(MemoryDeviceGroup {
            device_indices: vec![1, 0],
            split_regions: vec![Rect {
                offset: [0, 0],
                extent: [16, 8],
            }],
        })
    );
    assert_eq!(
        decoded.external_properties,
        Some(ExternalFormatProperties {
            format: 37,
            format_features: 1,
            ycbcr_model: 2,
            ycbcr_range: 1,
            x_chroma_offset: 0,
            y_chroma_offset: 1,
            components: [0, 1, 2, 3],
        })
    );
    assert_eq!(decoded.migration_format, Some(37));
    assert!(decoded.migration_sampled);
    assert_eq!(decoded.mip_levels, 2);
    assert_eq!(decoded.array_layers, 3);
    assert_eq!(decoded.samples, 4);
    assert_eq!(decoded.queue_families, vec![2, 3]);
    assert_eq!(decoded.view_formats, vec![37, 44]);
    assert_eq!(decoded.stencil_usage, Some(8));
    assert_eq!(decoded.downsample_factors, Some(0x15));
    assert_eq!(decoded.optical_flow_usage, Some(0x2));
    assert_eq!(
        decoded.compression,
        Some(lampas_model::vulkan::ImageCompressionControl {
            flags: 2,
            plane_count: 2,
            fixed_rate_flags: vec![1 << 7, 0],
        })
    );
    assert_eq!(decoded.initial_layout, 5);
    assert_eq!(decoded.memory.memory, Some(ObjectId::from_raw(9)));
    assert_eq!(decoded.memory.offset, 128);
    assert_eq!(decoded.memory.size, 4096);

    let properties = ExternalFormatProperties {
        format: 37,
        format_features: 1,
        ycbcr_model: 2,
        ycbcr_range: 1,
        x_chroma_offset: 0,
        y_chroma_offset: 1,
        components: [0, 1, 2, 3],
    };
    let Object::SamplerYcbcrConversion(conversion) =
        round_trip_object(Object::SamplerYcbcrConversion(SamplerYcbcrConversion {
            format: 0,
            model: 2,
            range: 1,
            components: [0, 1, 2, 3],
            x_chroma_offset: 0,
            y_chroma_offset: 1,
            chroma_filter: 1,
            force_explicit_reconstruction: true,
            external_format: Some(0xfeed_1234),
            migration: Some(properties),
        }))
    else {
        panic!("expected sampler YCbCr conversion");
    };
    assert_eq!(conversion.external_format, Some(0xfeed_1234));
    assert_eq!(conversion.migration, Some(properties));
    assert_eq!(ExternalHandleKind::AndroidHardwareBuffer.code(), 3);
    assert_eq!(
        ExternalHandleKind::from_code(3),
        Some(ExternalHandleKind::AndroidHardwareBuffer)
    );
    let image = sample_image();
    assert_eq!(image.effective_format(), 37);
    assert!(image.migrated_external());

    let memory = Memory {
        allocation_size: 4096,
        memory_type_index: 3,
        dedicated: Some(DedicatedMemory::Buffer(ObjectId::from_raw(9))),
        external: Some(ExternalMemory {
            export_handle_types: 0x1,
            import: Some(ExternalHandle {
                kind: ExternalHandleKind::HostPointer,
                handle_type: 0x40,
                value: 0x7ff0_0000_1000,
            }),
            export: Some(ExternalHandle {
                kind: ExternalHandleKind::Fd,
                handle_type: 0x4,
                value: 7,
            }),
            origin: Some(ObjectId::from_raw(11)),
        }),
        device_address_alignment: Some(0x10000),
        allocation_flags: 0x3,
        device_mask: 0x5,
    };
    let Object::Memory(decoded) = round_trip_object(Object::Memory(memory)) else {
        panic!("expected memory object");
    };
    assert_eq!(decoded.allocation_size, 4096);
    assert_eq!(decoded.memory_type_index, 3);
    assert_eq!(decoded.device_address_alignment, Some(0x10000));
    assert_eq!(decoded.allocation_flags, 0x3);
    assert_eq!(decoded.device_mask, 0x5);
    assert_eq!(
        decoded.dedicated,
        Some(DedicatedMemory::Buffer(ObjectId::from_raw(9)))
    );
    let external = decoded.external.expect("external memory");
    assert_eq!(external.export_handle_types, 0x1);
    assert_eq!(
        external.import,
        Some(ExternalHandle {
            kind: ExternalHandleKind::HostPointer,
            handle_type: 0x40,
            value: 0x7ff0_0000_1000,
        })
    );
    assert_eq!(
        external.export,
        Some(ExternalHandle {
            kind: ExternalHandleKind::Fd,
            handle_type: 0x4,
            value: 7,
        })
    );
    assert_eq!(external.origin, Some(ObjectId::from_raw(11)));
    let plain = Memory {
        allocation_size: 16,
        memory_type_index: 0,
        dedicated: None,
        external: None,
        device_address_alignment: None,
        allocation_flags: 0,
        device_mask: 0,
    };
    let Object::Memory(decoded) = round_trip_object(Object::Memory(plain)) else {
        panic!("expected memory object");
    };
    assert!(decoded.external.is_none());
    assert!(decoded.dedicated.is_none());
    assert!(decoded.device_address_alignment.is_none());

    let layout = Object::DescriptorSetLayout(DescriptorSetLayout {
        flags: 0x4,
        bindings: vec![DescriptorBinding {
            binding: 1,
            descriptor_type: 7,
            count: 3,
            stages: 0x10,
            flags: 2,
            immutable_samplers: vec![ObjectId::from_raw(20)],
            mutable_types: vec![37, 44],
        }],
        descriptor_buffer: Some(DescriptorBufferLayout {
            size: 256,
            binding_offsets: vec![0, 64],
        }),
    });
    let Object::DescriptorSetLayout(decoded) = round_trip_object(layout) else {
        panic!("expected descriptor set layout object");
    };
    assert_eq!(decoded.flags, 0x4);
    assert_eq!(decoded.bindings.len(), 1);
    assert_eq!(decoded.bindings[0].binding, 1);
    assert_eq!(decoded.bindings[0].descriptor_type, 7);
    assert_eq!(
        decoded.bindings[0].immutable_samplers,
        vec![ObjectId::from_raw(20)]
    );
    assert_eq!(decoded.bindings[0].mutable_types, vec![37, 44]);
    let buffer = decoded.descriptor_buffer.expect("descriptor buffer layout");
    assert_eq!(buffer.size, 256);
    assert_eq!(buffer.binding_offsets, vec![0, 64]);

    let counts = DescriptorCounts::of(&[(3, 2), (1, 4)]);
    assert_eq!(counts.entries()[0].binding, 1);
    assert_eq!(counts.get(1), Some(4));
    assert_eq!(counts.get(3), Some(2));
    assert_eq!(counts.get(2), None);
    assert_eq!(counts.total(), 6);
}

#[test]
fn buffer_round_trips_extended_usage_flags() {
    let buffer = Buffer {
        size: 4096,
        usage: 0x1_0002_0123,
        usage_flags2: true,
        flags: 0,
        sharing_mode: 0,
        queue_families: Vec::new(),
        external_handle_types: 0,
        device_address_alignment: Some(0x10000),
        memory: MemoryBinding::default(),
        memory_group: None,
        video_profiles: Vec::new(),
    };
    assert!(buffer.contains_usage(0x100));
    assert!(buffer.contains_usage(0x1_0000_0000));
    assert!(!buffer.contains_usage(0x8));
    let Object::Buffer(decoded) = round_trip_object(Object::Buffer(buffer)) else {
        panic!("expected buffer object");
    };
    assert_eq!(decoded.usage, 0x1_0002_0123);
    assert_eq!(decoded.device_address_alignment, Some(0x10000));
    assert!(decoded.usage_flags2);
}

#[test]
fn buffer_view_round_trips_extended_usage_flags() {
    let view = BufferView {
        buffer: ObjectId::from_raw(5),
        format: 37,
        offset: 64,
        size: 1024,
        usage_flags2: Some(0x1_0000_0040),
    };
    let Object::BufferView(decoded) = round_trip_object(Object::BufferView(view)) else {
        panic!("expected buffer view object");
    };
    assert_eq!(decoded.buffer, ObjectId::from_raw(5));
    assert_eq!(decoded.format, 37);
    assert_eq!(decoded.offset, 64);
    assert_eq!(decoded.size, 1024);
    assert_eq!(decoded.usage_flags2, Some(0x1_0000_0040));

    let plain = BufferView {
        usage_flags2: None,
        ..decoded
    };
    let Object::BufferView(decoded) = round_trip_object(Object::BufferView(plain)) else {
        panic!("expected buffer view object");
    };
    assert_eq!(decoded.usage_flags2, None);
}

#[test]
fn image_compression_control_rejects_plane_mismatch() {
    let control = lampas_model::vulkan::ImageCompressionControl {
        flags: 2,
        plane_count: 1,
        fixed_rate_flags: vec![1, 2],
    };
    let mut writer = Writer::new();
    assert!(matches!(
        control.encode(&mut writer),
        Err(Error::OutOfRange { .. })
    ));
}

#[test]
fn optical_flow_session_object_round_trips() {
    let session = OpticalFlowSession {
        width: 1920,
        height: 1080,
        image_format: 44,
        flow_vector_format: 1_000_464_000,
        cost_format: 0,
        output_grid_size: 4,
        hint_grid_size: 0,
        performance_level: 1,
        flags: 0x2,
    };
    let Object::OpticalFlowSession(decoded) =
        round_trip_object(Object::OpticalFlowSession(session))
    else {
        panic!("expected optical flow session object");
    };
    assert_eq!(decoded, session);
    assert_eq!(
        Object::OpticalFlowSession(decoded).kind(),
        ObjectKind::OpticalFlowSession
    );
}

#[test]
fn cuda_and_cu_module_and_function_objects_round_trip() {
    let objects = [
        (
            Object::CudaModule(CudaModule {
                code: b".version 8.0\n.entry write_value() { ret; }\n".to_vec(),
            }),
            ObjectKind::CudaModule,
        ),
        (
            Object::CudaFunction(CudaFunction {
                module: ObjectId::from_raw(7),
                name: "write_value".to_owned(),
            }),
            ObjectKind::CudaFunction,
        ),
        (
            Object::CuModule(CuModule {
                code: vec![0x7f, b'E', b'L', b'F', 0, 1, 2, 3],
                use64bit_texturing: Some(true),
            }),
            ObjectKind::CuModule,
        ),
        (
            Object::CuModule(CuModule {
                code: vec![1, 2, 3],
                use64bit_texturing: None,
            }),
            ObjectKind::CuModule,
        ),
        (
            Object::CuFunction(CuFunction {
                module: ObjectId::from_raw(8),
                name: "kernel".to_owned(),
            }),
            ObjectKind::CuFunction,
        ),
    ];
    for (object, kind) in objects {
        let debug = format!("{object:?}");
        let decoded = round_trip_object(object);
        assert_eq!(format!("{decoded:?}"), debug);
        assert_eq!(decoded.kind(), kind);
    }
}

#[test]
fn object_decode_rejects_unknown_tags_out_of_range_fields_and_missing_dimensions() {
    assert!(matches!(
        Object::decode(&mut Reader::new(&[250_u8])),
        Err(Error::UnknownTag {
            kind: "object",
            value: 250
        })
    ));
    let mut base = sample_image();
    base.external_format = None;
    base.external_properties = None;
    let mut writer = Writer::new();
    Object::Image(base).encode(&mut writer).unwrap();
    let encoded = writer.finish();
    let mut huge = encoded.clone();
    huge[20..28].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(matches!(
        Object::decode(&mut Reader::new(&huge)),
        Err(Error::OutOfRange {
            kind: "image migration format",
            ..
        })
    ));
    let mut zero_mips = encoded;
    zero_mips[28..32].copy_from_slice(&0_u32.to_le_bytes());
    assert!(matches!(
        Object::decode(&mut Reader::new(&zero_mips)),
        Err(Error::MissingDimension {
            kind: "mip level count"
        })
    ));

    let memory = Memory {
        allocation_size: 16,
        memory_type_index: 0,
        dedicated: None,
        external: Some(ExternalMemory {
            export_handle_types: 0,
            import: None,
            export: Some(ExternalHandle {
                kind: ExternalHandleKind::Win32,
                handle_type: 0x40,
                value: 7,
            }),
            origin: None,
        }),
        device_address_alignment: None,
        allocation_flags: 0,
        device_mask: 0,
    };
    let mut writer = Writer::new();
    Object::Memory(memory).encode(&mut writer).unwrap();
    let mut encoded = writer.finish();
    encoded[21] = 9;
    assert!(matches!(
        Object::decode(&mut Reader::new(&encoded)),
        Err(Error::UnknownTag {
            kind: "external handle kind",
            value: 9
        })
    ));

    let mut empty_tensor = Writer::new();
    empty_tensor.u8(34);
    empty_tensor.u64(0);
    empty_tensor.u32(0);
    empty_tensor.u32(0);
    empty_tensor.count(0).unwrap();
    assert!(matches!(
        Object::decode(&mut Reader::new(&empty_tensor.finish())),
        Err(Error::MissingDimension {
            kind: "tensor dimension count"
        })
    ));
    let mut huge_tensor = Writer::new();
    huge_tensor.u8(34);
    huge_tensor.u64(0);
    huge_tensor.u32(0);
    huge_tensor.u32(0);
    huge_tensor.count(65).unwrap();
    for _ in 0..65 {
        huge_tensor.u64(1);
    }
    assert!(matches!(
        Object::decode(&mut Reader::new(&huge_tensor.finish())),
        Err(Error::OutOfRange {
            kind: "tensor dimension count",
            value: 65,
            limit: 64
        })
    ));
}

#[test]
fn tile_shading_render_pass_and_subpass_shading_pipeline_round_trip() {
    let render_pass = lampas_model::vulkan::RenderPass {
        flags: 2,
        attachments: Vec::new(),
        subpasses: Vec::new(),
        dependencies: Vec::new(),
        correlation_masks: Vec::new(),
        density_map: None,
        tile_shading: Some(lampas_model::vulkan::RenderPassTileShading {
            flags: 3,
            apron: [12, 8],
        }),
    };
    let Object::RenderPass(decoded) = round_trip_object(Object::RenderPass(render_pass)) else {
        panic!("expected render pass object");
    };
    assert_eq!(
        decoded.tile_shading,
        Some(lampas_model::vulkan::RenderPassTileShading {
            flags: 3,
            apron: [12, 8],
        })
    );

    let pipeline = lampas_model::vulkan::ComputePipeline {
        layout: ObjectId::from_raw(3),
        stage: lampas_model::vulkan::PipelineStage {
            stage: 0x4000,
            module: ObjectId::from_raw(4),
            entry_point: "main".to_owned(),
            specialization: Default::default(),
            mappings: Vec::new(),
            node: None,
        },
        flags: 1,
        flags2: 2,
        indirect: None,
        subpass_shading: Some(lampas_model::vulkan::SubpassShadingPipeline {
            render_pass: ObjectId::from_raw(9),
            subpass: 1,
        }),
        binaries: Vec::new(),
    };
    let Object::ComputePipeline(decoded) = round_trip_object(Object::ComputePipeline(pipeline))
    else {
        panic!("expected compute pipeline object");
    };
    assert_eq!(
        decoded.subpass_shading,
        Some(lampas_model::vulkan::SubpassShadingPipeline {
            render_pass: ObjectId::from_raw(9),
            subpass: 1,
        })
    );
}

#[test]
fn partitioned_acceleration_structure_descriptor_round_trips_device_address() {
    use lampas_model::vulkan::{DescriptorBindingContent, DescriptorContent, DescriptorKind};
    let binding = DescriptorBindingContent {
        binding: 2,
        array_index: 1,
        descriptor_type: DescriptorKind::PartitionedAccelerationStructure,
        content: DescriptorContent::DeviceAddress {
            buffer: ObjectId::from_raw(9),
            offset: 256,
        },
    };
    let mut writer = Writer::new();
    binding.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = DescriptorBindingContent::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(
        decoded.descriptor_type,
        DescriptorKind::PartitionedAccelerationStructure
    );
    assert_eq!(
        DescriptorKind::from_vulkan(1_000_570_000),
        Some(decoded.descriptor_type)
    );
    assert!(matches!(
        decoded.content,
        DescriptorContent::DeviceAddress { buffer, offset }
            if buffer == ObjectId::from_raw(9) && offset == 256
    ));
}

#[test]
fn tensor_objects_views_descriptors_and_dedicated_memory_round_trip() {
    let tensor = Tensor {
        flags: 0x3,
        tiling: 1,
        format: 106,
        dimensions: vec![4, 8, 16],
        strides: vec![128, 16, 1],
        usage: 0x7,
        sharing_mode: 1,
        queue_families: vec![2, 5],
        external_handle_types: 0x40,
        memory: MemoryBinding {
            memory: Some(ObjectId::from_raw(7)),
            offset: 4096,
            size: 32768,
        },
    };
    let Object::Tensor(decoded) = round_trip_object(Object::Tensor(tensor.clone())) else {
        panic!("expected tensor object");
    };
    assert_eq!(decoded, tensor);
    assert_eq!(Object::Tensor(decoded).kind(), ObjectKind::Tensor);

    let view = TensorView {
        tensor: ObjectId::from_raw(12),
        format: 106,
        flags: 0x9,
    };
    let Object::TensorView(decoded) = round_trip_object(Object::TensorView(view.clone())) else {
        panic!("expected tensor view object");
    };
    assert_eq!(decoded, view);
    assert_eq!(Object::TensorView(decoded).kind(), ObjectKind::TensorView);

    let memory = Memory {
        allocation_size: 32768,
        memory_type_index: 2,
        dedicated: Some(DedicatedMemory::Tensor(ObjectId::from_raw(12))),
        external: None,
        device_address_alignment: None,
        allocation_flags: 0,
        device_mask: 0,
    };
    let Object::Memory(decoded) = round_trip_object(Object::Memory(memory)) else {
        panic!("expected memory object");
    };
    assert_eq!(
        decoded.dedicated,
        Some(DedicatedMemory::Tensor(ObjectId::from_raw(12)))
    );

    let binding = DescriptorBindingContent {
        binding: 3,
        array_index: 2,
        descriptor_type: DescriptorKind::Tensor,
        content: DescriptorContent::Tensor {
            view: ObjectId::from_raw(13),
        },
    };
    let mut writer = Writer::new();
    binding.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = DescriptorBindingContent::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded.descriptor_type, DescriptorKind::Tensor);
    assert!(matches!(
        decoded.content,
        DescriptorContent::Tensor { view } if view == ObjectId::from_raw(13)
    ));
    assert_eq!(
        DescriptorKind::from_vulkan(1_000_460_000),
        Some(DescriptorKind::Tensor)
    );
    assert_eq!(DescriptorKind::from_raw(15), Some(DescriptorKind::Tensor));
    assert!(DescriptorKind::Tensor.writable());
}

#[test]
fn data_graph_pipeline_and_session_round_trip() {
    use lampas_model::vulkan::{
        DataGraphConstant, DataGraphEngine, DataGraphNodeConnection, DataGraphOpticalFlow,
        DataGraphPipeline, DataGraphPipelineSession, DataGraphPipelineSource, DataGraphResource,
        DataGraphSessionBinding, DataGraphShader, DataGraphSingleNode, DataGraphSparsity,
        DataGraphTensorDescription, Specialization, SpecializationConstant,
    };
    let tensor = DataGraphTensorDescription {
        tiling: 1,
        format: 100,
        dimensions: vec![4, 8, 2],
        strides: Vec::new(),
        usage: 0x20,
    };
    let pipeline = DataGraphPipeline {
        flags: 0x1_0000_0000,
        layout: ObjectId::from_raw(3),
        resources: vec![DataGraphResource {
            descriptor_set: 1,
            binding: 4,
            array_element: 2,
            image_layout: Some(3),
            tensor: Some(tensor.clone()),
        }],
        source: DataGraphPipelineSource::Shader(DataGraphShader {
            module: ObjectId::from_raw(8),
            entry_point: "main_graph".to_owned(),
            specialization: Specialization {
                constants: vec![SpecializationConstant {
                    id: 2,
                    offset: 4,
                    size: 8,
                }],
                data: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
            },
            constants: vec![DataGraphConstant {
                id: 7,
                data: vec![0x11; 64],
                tensor: Some(tensor.clone()),
                sparsity: vec![DataGraphSparsity {
                    dimension: 0,
                    zero_count: 2,
                    group_size: 4,
                }],
            }],
        }),
        compiler_options: Some("--enable-fast".to_owned()),
        engines: Some(vec![DataGraphEngine {
            ty: 0,
            is_foreign: false,
        }]),
        neural_statistics: Some(true),
        identifier: Some(vec![9, 8, 7, 6]),
    };
    let Object::DataGraphPipeline(decoded) =
        round_trip_object(Object::DataGraphPipeline(Box::new(pipeline.clone())))
    else {
        panic!("expected data graph pipeline object");
    };
    assert_eq!(decoded.flags, pipeline.flags);
    assert_eq!(decoded.layout, pipeline.layout);
    assert_eq!(decoded.resources, pipeline.resources);
    let DataGraphPipelineSource::Shader(shader) = &decoded.source else {
        panic!("expected shader source");
    };
    assert_eq!(shader.module, ObjectId::from_raw(8));
    assert_eq!(shader.entry_point, "main_graph");
    assert_eq!(shader.specialization.constants.len(), 1);
    assert_eq!(
        shader.specialization.data,
        pipeline_shader_specialization_data()
    );
    assert_eq!(shader.constants.len(), 1);
    assert_eq!(decoded.compiler_options, pipeline.compiler_options);
    assert_eq!(decoded.engines, pipeline.engines);
    assert_eq!(decoded.neural_statistics, Some(true));
    assert_eq!(decoded.identifier, Some(vec![9, 8, 7, 6]));
    assert_eq!(
        Object::DataGraphPipeline(decoded).kind(),
        ObjectKind::DataGraphPipeline
    );

    let optical_flow = DataGraphOpticalFlow {
        width: 640,
        height: 480,
        image_format: 37,
        flow_vector_format: 100,
        cost_format: 0,
        output_grid_size: 4,
        hint_grid_size: 0,
        performance_level: 2,
        flags: 1,
    };
    let single_node_pipeline = DataGraphPipeline {
        flags: 0,
        layout: ObjectId::from_raw(4),
        resources: Vec::new(),
        source: DataGraphPipelineSource::SingleNode(DataGraphSingleNode {
            node_type: 1_000_631_000,
            connections: vec![
                DataGraphNodeConnection {
                    set: 0,
                    binding: 0,
                    connection: 1_000_631_000,
                },
                DataGraphNodeConnection {
                    set: 0,
                    binding: 1,
                    connection: 1_000_631_003,
                },
            ],
            optical_flow: Some(optical_flow),
        }),
        compiler_options: None,
        engines: None,
        neural_statistics: Some(false),
        identifier: None,
    };
    let Object::DataGraphPipeline(decoded) = round_trip_object(Object::DataGraphPipeline(
        Box::new(single_node_pipeline.clone()),
    )) else {
        panic!("expected single node pipeline");
    };
    let DataGraphPipelineSource::SingleNode(node) = &decoded.source else {
        panic!("expected single node source");
    };
    assert_eq!(node.node_type, 1_000_631_000);
    assert_eq!(node.connections.len(), 2);
    assert_eq!(node.optical_flow, Some(optical_flow));
    assert_eq!(decoded.neural_statistics, Some(false));
    assert_eq!(decoded.identifier, None);

    let identifier_pipeline = DataGraphPipeline {
        flags: 0x100,
        layout: ObjectId::from_raw(5),
        resources: Vec::new(),
        source: DataGraphPipelineSource::Identifier(vec![1, 2, 3]),
        compiler_options: None,
        engines: None,
        neural_statistics: None,
        identifier: Some(vec![1, 2, 3]),
    };
    let Object::DataGraphPipeline(decoded) =
        round_trip_object(Object::DataGraphPipeline(Box::new(identifier_pipeline)))
    else {
        panic!("expected identifier pipeline");
    };
    assert_eq!(
        decoded.source,
        DataGraphPipelineSource::Identifier(vec![1, 2, 3])
    );

    let session = DataGraphPipelineSession {
        flags: 0x2,
        pipeline: ObjectId::from_raw(9),
        bindings: vec![DataGraphSessionBinding {
            bind_point: 1_000_631_001,
            object_index: 1,
            memory: ObjectId::from_raw(10),
            offset: 4096,
            size: 65536,
        }],
        neural_statistics: Some(2),
    };
    let Object::DataGraphPipelineSession(decoded) =
        round_trip_object(Object::DataGraphPipelineSession(session.clone()))
    else {
        panic!("expected data graph pipeline session object");
    };
    assert_eq!(decoded.flags, session.flags);
    assert_eq!(decoded.pipeline, session.pipeline);
    assert_eq!(decoded.bindings, session.bindings);
    assert_eq!(decoded.neural_statistics, Some(2));
    assert_eq!(
        Object::DataGraphPipelineSession(decoded).kind(),
        ObjectKind::DataGraphPipelineSession
    );

    assert_eq!(tensor.byte_size().unwrap(), 256);
}

fn pipeline_shader_specialization_data() -> Vec<u8> {
    vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
}

#[test]
fn execution_graph_pipeline_round_trips_stages_libraries_base_and_nodes() {
    use lampas_model::vulkan::{
        ExecutionGraphNode, ExecutionGraphPipeline, PipelineStage, PipelineStageNode,
        Specialization, SpecializationConstant,
    };
    let pipeline = ExecutionGraphPipeline {
        layout: ObjectId::from_raw(2),
        stages: vec![
            PipelineStage {
                stage: 0x20,
                module: ObjectId::from_raw(8),
                entry_point: "main".to_owned(),
                specialization: Specialization {
                    constants: vec![SpecializationConstant {
                        id: 3,
                        offset: 4,
                        size: 8,
                    }],
                    data: vec![7; 12],
                },
                mappings: Vec::new(),
                node: Some(PipelineStageNode {
                    name: Some("root".to_owned()),
                    index: 7,
                }),
            },
            PipelineStage {
                stage: 0x20,
                module: ObjectId::from_raw(9),
                entry_point: "leaf".to_owned(),
                specialization: Specialization::default(),
                mappings: Vec::new(),
                node: Some(PipelineStageNode {
                    name: None,
                    index: u32::MAX,
                }),
            },
            PipelineStage {
                stage: 0x20,
                module: ObjectId::from_raw(10),
                entry_point: "implicit".to_owned(),
                specialization: Specialization::default(),
                mappings: Vec::new(),
                node: None,
            },
        ],
        libraries: vec![ObjectId::from_raw(3), ObjectId::from_raw(4)],
        base_pipeline: Some(ObjectId::from_raw(5)),
        flags: 0x4,
        flags2: 0x1_0000_0000,
        nodes: vec![
            ExecutionGraphNode {
                node_index: 11,
                name: "root".to_owned(),
                index: 7,
            },
            ExecutionGraphNode {
                node_index: 12,
                name: "implicit".to_owned(),
                index: 0,
            },
        ],
    };
    let Object::ExecutionGraphPipeline(decoded) =
        round_trip_object(Object::ExecutionGraphPipeline(Box::new(pipeline.clone())))
    else {
        panic!("expected execution graph pipeline object");
    };
    assert_eq!(decoded.layout, pipeline.layout);
    assert_eq!(decoded.libraries, pipeline.libraries);
    assert_eq!(decoded.base_pipeline, pipeline.base_pipeline);
    assert_eq!(decoded.flags, pipeline.flags);
    assert_eq!(decoded.flags2, pipeline.flags2);
    assert_eq!(decoded.nodes, pipeline.nodes);
    assert_eq!(decoded.stages.len(), 3);
    assert_eq!(decoded.stages[0].stage, 0x20);
    assert_eq!(decoded.stages[0].module, ObjectId::from_raw(8));
    assert_eq!(decoded.stages[0].entry_point, "main");
    assert_eq!(
        decoded.stages[0].specialization,
        pipeline.stages[0].specialization
    );
    assert_eq!(decoded.stages[0].node, pipeline.stages[0].node);
    assert_eq!(decoded.stages[1].node, pipeline.stages[1].node);
    assert_eq!(decoded.stages[2].node, None);
    assert_eq!(
        Object::ExecutionGraphPipeline(decoded).kind(),
        ObjectKind::ExecutionGraphPipeline
    );
}

#[test]
fn execution_graph_and_data_graph_raw_structures_match_the_vulkan_abi() {
    use lampas_model::vulkan::data_graph as dg;
    use lampas_model::vulkan::execution_graph as eg;
    use std::mem::{offset_of, size_of};

    assert_eq!(size_of::<eg::ExecutionGraphPipelineCreateInfoAmdx>(), 64);
    assert_eq!(
        offset_of!(eg::ExecutionGraphPipelineCreateInfoAmdx, flags),
        16
    );
    assert_eq!(
        offset_of!(eg::ExecutionGraphPipelineCreateInfoAmdx, p_library_info),
        32
    );
    assert_eq!(
        offset_of!(
            eg::ExecutionGraphPipelineCreateInfoAmdx,
            base_pipeline_index
        ),
        56
    );
    assert_eq!(size_of::<eg::PipelineShaderStageNodeCreateInfoAmdx>(), 32);
    assert_eq!(
        offset_of!(eg::PipelineShaderStageNodeCreateInfoAmdx, index),
        24
    );
    assert_eq!(size_of::<eg::ExecutionGraphPipelineScratchSizeAmdx>(), 40);
    assert_eq!(size_of::<eg::DispatchGraphInfoAmdx>(), 24);
    assert_eq!(offset_of!(eg::DispatchGraphInfoAmdx, payloads), 8);
    assert_eq!(offset_of!(eg::DispatchGraphInfoAmdx, payload_stride), 16);
    assert_eq!(size_of::<eg::DispatchGraphCountInfoAmdx>(), 24);
    assert_eq!(offset_of!(eg::DispatchGraphCountInfoAmdx, infos), 8);
    assert_eq!(offset_of!(eg::DispatchGraphCountInfoAmdx, stride), 16);

    assert_eq!(
        size_of::<dg::DataGraphPipelineOpticalFlowDispatchInfoArm>(),
        24
    );
    assert_eq!(
        offset_of!(dg::DataGraphPipelineOpticalFlowDispatchInfoArm, flags),
        16
    );
    assert_eq!(
        offset_of!(
            dg::DataGraphPipelineOpticalFlowDispatchInfoArm,
            mean_flow_l1_norm_hint
        ),
        20
    );
    assert_eq!(
        size_of::<dg::DataGraphPipelineOpticalFlowCreateInfoArm>(),
        56
    );
    assert_eq!(
        offset_of!(dg::DataGraphPipelineOpticalFlowCreateInfoArm, flags),
        48
    );
    assert_eq!(
        size_of::<dg::DataGraphPipelineSingleNodeCreateInfoArm>(),
        32
    );
    assert_eq!(
        offset_of!(dg::DataGraphPipelineSingleNodeCreateInfoArm, p_connections),
        24
    );
    assert_eq!(
        size_of::<dg::DataGraphPipelineSingleNodeConnectionArm>(),
        32
    );
    assert_eq!(
        size_of::<dg::DataGraphPipelineNeuralStatisticsCreateInfoArm>(),
        24
    );
    assert_eq!(
        size_of::<dg::DataGraphPipelineSessionNeuralStatisticsCreateInfoArm>(),
        24
    );
    assert_eq!(
        size_of::<dg::DataGraphPipelineResourceInfoImageLayoutArm>(),
        24
    );
    assert_eq!(
        size_of::<dg::DataGraphPipelineIdentifierCreateInfoArm>(),
        32
    );
    assert_eq!(size_of::<dg::DataGraphPipelinePropertyQueryResultArm>(), 40);
    assert_eq!(size_of::<dg::DataGraphPipelineCreateInfoArm>(), 48);
    assert_eq!(size_of::<dg::DataGraphPipelineDispatchInfoArm>(), 24);
    assert_eq!(
        size_of::<dg::DataGraphPipelineOpticalFlowDispatchInfoArm>(),
        24
    );
}

#[test]
fn custom_resolve_render_pass_and_shader_object_round_trip() {
    use lampas_model::vulkan::{CustomResolve, RenderPassSubpass, ShaderObject};
    let pass = lampas_model::vulkan::RenderPass {
        flags: 0,
        attachments: Vec::new(),
        subpasses: vec![RenderPassSubpass {
            flags: 0x0c,
            view_mask: 0,
            ..Default::default()
        }],
        dependencies: Vec::new(),
        correlation_masks: Vec::new(),
        density_map: None,
        tile_shading: None,
    };
    let Object::RenderPass(decoded) = round_trip_object(Object::RenderPass(pass)) else {
        panic!("expected render pass object");
    };
    assert_eq!(decoded.subpasses[0].flags, 0x0c);

    let samples = lampas_model::vulkan::MultisampledRenderToSingleSampled {
        enabled: true,
        rasterization_samples: 4,
    };
    let pass = lampas_model::vulkan::RenderPass {
        flags: 0,
        attachments: Vec::new(),
        subpasses: vec![RenderPassSubpass {
            multisampled_render_to_single_sampled: Some(samples),
            ..Default::default()
        }],
        dependencies: Vec::new(),
        correlation_masks: Vec::new(),
        density_map: None,
        tile_shading: None,
    };
    let Object::RenderPass(decoded) = round_trip_object(Object::RenderPass(pass)) else {
        panic!("expected render pass object");
    };
    assert_eq!(
        decoded.subpasses[0].multisampled_render_to_single_sampled,
        Some(samples)
    );

    let swapchain = lampas_model::vulkan::Swapchain {
        format: 44,
        extent: [64, 32],
        image_count: 2,
        present_mode: 2,
        present_timing: false,
        flags: 0x100,
        device_group_modes: 0x4,
        compression: Some(lampas_model::vulkan::ImageCompressionControl {
            flags: 2,
            plane_count: 2,
            fixed_rate_flags: vec![1 << 7, 1 << 11],
        }),
    };
    let Object::Swapchain(decoded) = round_trip_object(Object::Swapchain(swapchain)) else {
        panic!("expected swapchain object");
    };
    assert_eq!(decoded.flags, 0x100);
    assert_eq!(decoded.device_group_modes, 0x4);
    assert_eq!(
        decoded.compression,
        Some(lampas_model::vulkan::ImageCompressionControl {
            flags: 2,
            plane_count: 2,
            fixed_rate_flags: vec![1 << 7, 1 << 11],
        })
    );
    assert_eq!(
        lampas_model::vulkan::swapchain_image_flags(0x1 | 0x2 | 0x4 | 0x100),
        0x1 | 0x800 | 0x8 | 0x40000
    );
    assert_eq!(lampas_model::vulkan::swapchain_image_flags(0x8 | 0x200), 0);

    let shader = ShaderObject {
        flags: 0,
        stage: 0x10,
        next_stage: 0,
        link_group: 7,
        code_type: 0,
        code: vec![1, 2, 3],
        entry_point: "main".to_owned(),
        set_layouts: Vec::new(),
        push_constants: Vec::new(),
        specialization: Default::default(),
        required_subgroup_size: None,
        mappings: Vec::new(),
        custom_resolve: Some(CustomResolve {
            enabled: true,
            color_formats: vec![37, 44],
            depth_format: 126,
            stencil_format: 127,
        }),
    };
    let Object::ShaderObject(decoded) = round_trip_object(Object::ShaderObject(shader)) else {
        panic!("expected shader object");
    };
    assert_eq!(decoded.link_group, 7);
    assert_eq!(
        decoded.custom_resolve,
        Some(CustomResolve {
            enabled: true,
            color_formats: vec![37, 44],
            depth_format: 126,
            stencil_format: 127,
        })
    );
}

#[test]
fn graphics_pipeline_round_trips_rendering_local_read_state() {
    use lampas_model::vulkan::{
        GraphicsPipeline, RenderingAttachmentLocation, RenderingInputAttachmentIndex,
        StencilOpState,
    };
    let pipeline = GraphicsPipeline {
        layout: ObjectId::from_raw(1),
        stages: Vec::new(),
        shader_groups: Vec::new(),
        referenced_pipelines: Vec::new(),
        render_pass: None,
        subpass: 0,
        rendering_color_formats: vec![37, 44],
        rendering_depth_format: 0,
        rendering_stencil_format: 0,
        topology: 3,
        primitive_restart: false,
        patch_control_points: 0,
        viewports: Vec::new(),
        scissors: Vec::new(),
        polygon_mode: 0,
        cull_mode: 0,
        front_face: 0,
        line_width: 1.0,
        depth_bias: [0.0; 3],
        depth_bias_enable: false,
        rasterizer_discard: false,
        depth_clamp: false,
        samples: 1,
        sample_shading: false,
        min_sample_shading: 0.0,
        sample_mask: [0, 0],
        alpha_to_coverage: false,
        alpha_to_one: false,
        depth_test: false,
        depth_write: false,
        depth_compare: 0,
        depth_bounds_test: false,
        depth_bounds: [0.0; 2],
        stencil_test: false,
        stencil_front: StencilOpState::default(),
        stencil_back: StencilOpState::default(),
        logic_op: 0,
        logic_op_enable: false,
        blend_constants: [0.0; 4],
        color_attachments: Vec::new(),
        dynamic_states: Vec::new(),
        vertex_bindings: Vec::new(),
        vertex_attributes: Vec::new(),
        rendering_view_mask: 0,
        provoking_vertex_mode: 0,
        line_rasterization_mode: 0,
        line_stipple_enable: false,
        line_stipple_factor: 1,
        line_stipple_pattern: 0,
        flags: 0,
        flags2: 0,
        library_flags: 0,
        states: 0,
        libraries: Vec::new(),
        depth_clip_enable: None,
        conservative: None,
        fragment_shading_rate: None,
        sample_locations: None,
        discard_rectangles: None,
        viewport_w_scaling: None,
        coarse_sample_order: None,
        coverage: None,
        rasterization_stream: None,
        depth_clamp_control: None,
        viewport_swizzle: None,
        coverage_to_color: None,
        shading_rate_image: None,
        fragment_shading_rate_enum: None,
        representative_fragment_test: None,
        custom_resolve: None,
        attachment_location: Some(RenderingAttachmentLocation {
            color_attachment_count: 2,
            color_attachment_locations: vec![1, 0],
        }),
        input_attachment_index: Some(RenderingInputAttachmentIndex {
            color_attachment_count: 2,
            color_attachment_input_indices: vec![u32::MAX, 3],
            depth_input_attachment_index: Some(1),
            stencil_input_attachment_index: None,
        }),
        binaries: Vec::new(),
    };
    let Object::GraphicsPipeline(decoded) =
        round_trip_object(Object::GraphicsPipeline(Box::new(pipeline)))
    else {
        panic!("expected graphics pipeline object");
    };
    assert_eq!(
        decoded.attachment_location,
        Some(RenderingAttachmentLocation {
            color_attachment_count: 2,
            color_attachment_locations: vec![1, 0],
        })
    );
    assert_eq!(
        decoded.input_attachment_index,
        Some(RenderingInputAttachmentIndex {
            color_attachment_count: 2,
            color_attachment_input_indices: vec![u32::MAX, 3],
            depth_input_attachment_index: Some(1),
            stencil_input_attachment_index: None,
        })
    );
}

#[test]
fn pipeline_binary_and_shader_instrumentation_objects_round_trip() {
    let binary = Object::PipelineBinary(lampas_model::vulkan::PipelineBinary {
        key: vec![1, 2, 3, 4],
        data: vec![5, 6, 7, 8],
    });
    let Object::PipelineBinary(decoded) = round_trip_object(binary) else {
        panic!("expected pipeline binary object");
    };
    assert_eq!(decoded.key, vec![1, 2, 3, 4]);
    assert_eq!(decoded.data, vec![5, 6, 7, 8]);

    let instrumentation =
        Object::ShaderInstrumentation(lampas_model::vulkan::ShaderInstrumentation {
            metric_count: 1,
            metrics: vec![lampas_model::vulkan::ShaderInstrumentationMetric {
                name: "cycles".to_owned(),
                description: "shader cycles".to_owned(),
            }],
        });
    let Object::ShaderInstrumentation(decoded) = round_trip_object(instrumentation) else {
        panic!("expected shader instrumentation object");
    };
    assert_eq!(decoded.metric_count, 1);
    assert_eq!(decoded.metrics[0].name, "cycles");
    assert_eq!(decoded.metrics[0].description, "shader cycles");
}

#[test]
fn nv_acceleration_structure_pipeline_and_descriptor_kind_round_trip() {
    use lampas_model::vulkan::{
        AccelerationStructure, BufferSlice, BuildGeometry, BuildRange, MemoryBinding,
        NvAccelerationStructure, RayTracingPipeline,
    };
    let structure = AccelerationStructure {
        kind: 0,
        flags: 6,
        size: 4096,
        device_address: 0,
        backing: None,
        backing_offset: 0,
        nv: Some(NvAccelerationStructure {
            instance_count: 4,
            geometries: vec![BuildGeometry::Aabbs {
                flags: 0,
                aabbs: BufferSlice {
                    buffer: ObjectId::from_raw(7),
                    offset: 24,
                },
                stride: 24,
            }],
            ranges: vec![BuildRange {
                primitive_count: 1,
                primitive_offset: 0,
                first_vertex: 0,
                transform_offset: 0,
            }],
            compacted_size: 2048,
            memory: MemoryBinding {
                memory: Some(ObjectId::from_raw(8)),
                offset: 64,
                size: 4096,
            },
            handle: 0x1234_5678,
        }),
    };
    let Object::AccelerationStructure(decoded) =
        round_trip_object(Object::AccelerationStructure(structure.clone()))
    else {
        panic!("expected acceleration structure object");
    };
    let nv = decoded.nv.as_ref().expect("NV acceleration structure data");
    assert_eq!(decoded.kind, structure.kind);
    assert_eq!(decoded.size, 4096);
    assert_eq!(nv.instance_count, 4);
    assert_eq!(nv.compacted_size, 2048);
    assert_eq!(nv.handle, 0x1234_5678);
    assert_eq!(nv.memory.memory, Some(ObjectId::from_raw(8)));
    assert_eq!(nv.memory.offset, 64);
    assert_eq!(nv.geometries.len(), 1);
    assert_eq!(nv.ranges.len(), 1);
    assert!(matches!(
        &nv.geometries[0],
        BuildGeometry::Aabbs { aabbs, stride, .. }
            if aabbs.buffer == ObjectId::from_raw(7) && aabbs.offset == 24 && *stride == 24
    ));
    assert_eq!(nv.ranges[0].primitive_count, 1);

    let pipeline = RayTracingPipeline {
        layout: ObjectId::from_raw(2),
        stages: Vec::new(),
        groups: Vec::new(),
        flags: 0,
        flags2: 0,
        max_recursion_depth: 2,
        dynamic_states: Vec::new(),
        libraries: Vec::new(),
        library_interface: None,
        allow_cluster_acceleration_structure: false,
        binaries: Vec::new(),
        nv: true,
    };
    let Object::RayTracingPipeline(decoded) =
        round_trip_object(Object::RayTracingPipeline(pipeline))
    else {
        panic!("expected ray tracing pipeline object");
    };
    assert!(decoded.nv);
    assert_eq!(decoded.max_recursion_depth, 2);

    assert_eq!(
        DescriptorKind::from_vulkan(1_000_165_000),
        Some(DescriptorKind::AccelerationStructureNv)
    );
    assert_eq!(
        DescriptorKind::from_raw(16),
        Some(DescriptorKind::AccelerationStructureNv)
    );
    assert_eq!(DescriptorKind::AccelerationStructureNv.code(), 16);
    assert!(!DescriptorKind::AccelerationStructureNv.writable());
}
