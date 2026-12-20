use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_model::Error;
use lampas_model::vulkan::command::tag;
use lampas_model::vulkan::video::{
    VideoAv1Dictionary, VideoEncodeH264Slice, VideoEncodeH265Slice, VideoH264ParametersAdd,
    VideoH264ParametersCreate, VideoH265ParametersAdd, VideoH265ParametersCreate,
};
use lampas_model::vulkan::{
    Buffer, Command, HostEvent, HostEventKind, Image, MemoryBinding, Object, QueryKind,
    QueryOrigin, QueryPool, QueryResult, StdBlob, StdPointer, VideoBeginCoding, VideoCodecProfile,
    VideoCodingControl, VideoDecode, VideoDecodeAv1Picture, VideoDecodeH264Picture,
    VideoDecodeH265Picture, VideoDecodePicture, VideoDecodeVp9Picture, VideoDownsampledPictures,
    VideoDpbSlot, VideoEncode, VideoEncodeAv1Picture, VideoEncodeH264Picture,
    VideoEncodeH265Picture, VideoEncodePicture, VideoEncodeRateControl, VideoGopRemaining,
    VideoInlineQuery, VideoInlineSessionParameters, VideoLevel, VideoPictureResource, VideoProfile,
    VideoProfileUsage, VideoQuantizationMap, VideoRateControl, VideoRateControlLayer,
    VideoRateControlLayerBounds, VideoRateControlLayerCodec, VideoRateControlState,
    VideoReferenceSlot, VideoRgbConversion, VideoSession, VideoSessionParameters,
    VideoSessionParametersUpdate, VideoStdHeader,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn plain_blob(byte: u8, size: usize) -> StdBlob {
    StdBlob {
        stride: size as u32,
        count: 1,
        data: vec![byte; size],
        pointers: Vec::new(),
    }
}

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

fn encode_blob(blob: &StdBlob) -> Vec<u8> {
    let mut writer = Writer::new();
    lampas_model::vulkan::video::encode_std_blob(&mut writer, blob).unwrap();
    writer.finish()
}

fn decode_blob(bytes: &[u8]) -> Result<StdBlob, Error> {
    let mut reader = Reader::new(bytes);
    let decoded = lampas_model::vulkan::video::decode_std_blob(&mut reader)?;
    reader.finish()?;
    Ok(decoded)
}

fn write_nested_blob(writer: &mut Writer, children: u32) {
    writer.u32(8);
    writer.u32(1);
    writer.count(8).unwrap();
    writer.bytes(&[0; 8]);
    if children == 0 {
        writer.count(0).unwrap();
    } else {
        writer.count(1).unwrap();
        writer.u32(0);
        writer.bool(true);
        write_nested_blob(writer, children - 1);
    }
}

fn sample_profile(codec: VideoCodecProfile) -> VideoProfile {
    VideoProfile {
        codec_operation: 0x1,
        chroma_subsampling: 0x2,
        luma_bit_depth: 0x1,
        chroma_bit_depth: 0x1,
        codec,
        usage: Some(VideoProfileUsage::Decode { usage_hints: 0x2 }),
        rgb_conversion: Some(false),
    }
}

fn all_profiles() -> Vec<VideoProfile> {
    vec![
        sample_profile(VideoCodecProfile::DecodeH264 {
            profile_idc: 100,
            picture_layout: 0x1,
        }),
        VideoProfile {
            usage: Some(VideoProfileUsage::Encode {
                usage_hints: 0x1,
                content_hints: 0x4,
                tuning_mode: 0x2,
            }),
            rgb_conversion: Some(true),
            ..sample_profile(VideoCodecProfile::DecodeH265 { profile_idc: 1 })
        },
        sample_profile(VideoCodecProfile::DecodeAv1 {
            profile: 0,
            film_grain_support: true,
        }),
        sample_profile(VideoCodecProfile::DecodeVp9 { profile: 2 }),
        sample_profile(VideoCodecProfile::EncodeH264 { profile_idc: 100 }),
        sample_profile(VideoCodecProfile::EncodeH265 { profile_idc: 1 }),
        sample_profile(VideoCodecProfile::EncodeAv1 { profile: 1 }),
    ]
}

fn sample_image() -> Image {
    Image {
        extent: [16, 16, 1],
        format: 1_000_156_003,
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
    }
}

fn picture_resource(view: u32) -> VideoPictureResource {
    VideoPictureResource {
        coded_offset: [-4, 2],
        coded_extent: [320, 240],
        base_array_layer: 1,
        image_view: id(view),
    }
}

fn reference_slot(index: i32, view: u32, codec: VideoDpbSlot) -> VideoReferenceSlot {
    VideoReferenceSlot {
        slot_index: index,
        picture: Some(picture_resource(view)),
        codec: Some(codec),
        dirty_intra_refresh_regions: Some(0x3),
    }
}

fn decode_command(
    picture: VideoDecodePicture,
    inline: Option<VideoInlineSessionParameters>,
) -> Command {
    let info = VideoDecode {
        flags: 0x1,
        src_buffer: id(4),
        src_buffer_offset: 16,
        src_buffer_range: 512,
        dst_picture: picture_resource(3),
        setup_reference_slot: Some(reference_slot(
            -1,
            3,
            VideoDpbSlot::DecodeH264(plain_blob(7, 16)),
        )),
        reference_slots: vec![reference_slot(
            0,
            5,
            VideoDpbSlot::DecodeH265(plain_blob(8, 16)),
        )],
        picture,
        inline_query: Some(VideoInlineQuery {
            query_pool: id(7),
            first_query: 1,
            query_count: 2,
        }),
        inline_parameters: inline,
    };
    let mut writer = Writer::new();
    writer.u8(tag::DECODE_VIDEO);
    info.encode_body(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::DecodeVideo { info: decoded } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*decoded, info);
    assert!(command.is_action());
    assert!(command.deep_bytes() > std::mem::size_of::<Command>() as u64);
    assert!(command.to_string().starts_with("DecodeVideo("));
    command
}

fn encode_command(picture: VideoEncodePicture, codec: VideoDpbSlot) -> Command {
    let info = VideoEncode {
        flags: 0x2,
        dst_buffer: id(8),
        dst_buffer_offset: 32,
        dst_buffer_range: 1024,
        src_picture: picture_resource(3),
        setup_reference_slot: Some(reference_slot(-1, 3, codec)),
        reference_slots: vec![reference_slot(
            0,
            5,
            VideoDpbSlot::EncodeH265(plain_blob(9, 16)),
        )],
        picture,
        inline_query: Some(VideoInlineQuery {
            query_pool: id(7),
            first_query: 2,
            query_count: 3,
        }),
        intra_refresh: Some([4, 2]),
        quantization_map: Some(VideoQuantizationMap {
            view: id(6),
            extent: [20, 12],
        }),
        rate_limited_quantization_map: Some(true),
        downsampled: Some(VideoDownsampledPictures {
            downsample_factors: 0x1,
            pictures: vec![picture_resource(9), picture_resource(10)],
            filter_class: 1,
            reference_source: 0,
            components: 0x3,
        }),
        preceding_externally_encoded_bytes: 64,
    };
    let mut writer = Writer::new();
    writer.u8(tag::ENCODE_VIDEO);
    info.encode_body(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::EncodeVideo { info: decoded } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*decoded, info);
    assert!(command.is_action());
    assert!(command.deep_bytes() > std::mem::size_of::<Command>() as u64);
    assert!(command.to_string().starts_with("EncodeVideo("));
    command
}

#[test]
fn std_blob_round_trips_nested_pointer_graph() {
    let leaf = StdBlob {
        stride: 4,
        count: 2,
        data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        pointers: vec![StdPointer {
            offset: 0,
            target: None,
        }],
    };
    let middle = StdBlob {
        stride: 8,
        count: 2,
        data: vec![9; 16],
        pointers: vec![
            StdPointer {
                offset: 0,
                target: Some(Box::new(leaf.clone())),
            },
            StdPointer {
                offset: 8,
                target: Some(Box::new(StdBlob {
                    stride: 8,
                    count: 1,
                    data: vec![10; 8],
                    pointers: Vec::new(),
                })),
            },
        ],
    };
    let root = StdBlob {
        stride: 8,
        count: 1,
        data: vec![11; 8],
        pointers: vec![StdPointer {
            offset: 0,
            target: Some(Box::new(middle)),
        }],
    };
    let bytes = encode_blob(&root);
    let decoded = decode_blob(&bytes).unwrap();
    assert_eq!(decoded, root);
    assert_eq!(
        decoded.pointers[0]
            .target
            .as_deref()
            .unwrap()
            .pointers
            .len(),
        2
    );
    assert!(decoded.deep_bytes() > root.data.len() as u64);
    drop(encode_blob(&decoded));
}

#[test]
fn std_blob_decode_rejects_invalid_shape_pointer_and_depth() {
    let zero_stride = StdBlob {
        stride: 0,
        count: 1,
        data: Vec::new(),
        pointers: Vec::new(),
    };
    assert!(matches!(
        decode_blob(&encode_blob(&zero_stride)),
        Err(Error::OutOfRange {
            kind: "video standard structure size",
            ..
        })
    ));
    let zero_count = StdBlob {
        stride: 4,
        count: 0,
        data: Vec::new(),
        pointers: Vec::new(),
    };
    assert!(matches!(
        decode_blob(&encode_blob(&zero_count)),
        Err(Error::OutOfRange {
            kind: "video standard structure size",
            ..
        })
    ));
    let short_data = StdBlob {
        stride: 8,
        count: 2,
        data: vec![0; 8],
        pointers: Vec::new(),
    };
    assert!(matches!(
        decode_blob(&encode_blob(&short_data)),
        Err(Error::OutOfRange {
            kind: "video standard structure bytes",
            ..
        })
    ));
    let misaligned = StdBlob {
        stride: 8,
        count: 1,
        data: vec![0; 8],
        pointers: vec![StdPointer {
            offset: 4,
            target: None,
        }],
    };
    assert!(matches!(
        decode_blob(&encode_blob(&misaligned)),
        Err(Error::OutOfRange {
            kind: "video standard structure pointer offset",
            ..
        })
    ));
    let out_of_range = StdBlob {
        stride: 8,
        count: 1,
        data: vec![0; 8],
        pointers: vec![StdPointer {
            offset: 8,
            target: None,
        }],
    };
    assert!(matches!(
        decode_blob(&encode_blob(&out_of_range)),
        Err(Error::OutOfRange {
            kind: "video standard structure pointer offset",
            ..
        })
    ));

    let mut nested = plain_blob(0, 8);
    for _ in 0..=lampas_model::vulkan::video::MAX_STD_BLOB_DEPTH {
        nested = StdBlob {
            stride: 8,
            count: 1,
            data: vec![0; 8],
            pointers: vec![StdPointer {
                offset: 0,
                target: Some(Box::new(nested)),
            }],
        };
    }
    let mut writer = Writer::new();
    assert!(matches!(
        lampas_model::vulkan::video::encode_std_blob(&mut writer, &nested),
        Err(Error::OutOfRange {
            kind: "video standard structure nesting",
            ..
        })
    ));

    let mut writer = Writer::new();
    write_nested_blob(
        &mut writer,
        lampas_model::vulkan::video::MAX_STD_BLOB_DEPTH as u32,
    );
    let bytes = writer.finish();
    assert!(matches!(
        decode_blob(&bytes),
        Err(Error::OutOfRange {
            kind: "video standard structure nesting",
            ..
        })
    ));
}

#[test]
fn video_session_and_session_parameters_round_trip() {
    let session = VideoSession {
        queue_family_index: 3,
        flags: 0x20,
        profile: sample_profile(VideoCodecProfile::DecodeH264 {
            profile_idc: 100,
            picture_layout: 0,
        }),
        picture_format: 1_000_156_003,
        max_coded_extent: [1920, 1080],
        reference_picture_format: 1_000_156_003,
        max_dpb_slots: 17,
        max_active_reference_pictures: 16,
        std_header: Some(VideoStdHeader {
            name: "VK_STD_vulkan_video_codec_h264_decode".to_owned(),
            spec_version: 1 << 22,
        }),
        encode_h264: Some(VideoLevel {
            use_max_level: true,
            max_level: 52,
        }),
        encode_h265: Some(VideoLevel {
            use_max_level: false,
            max_level: 153,
        }),
        encode_av1: Some(VideoLevel {
            use_max_level: true,
            max_level: 12,
        }),
        intra_refresh_mode: Some(1),
        rgb_conversion: Some(VideoRgbConversion {
            model: 2,
            range: 1,
            x_chroma_offset: 0,
            y_chroma_offset: 1,
        }),
        downsample_factors: Some(3),
    };
    let Object::VideoSession(decoded) = round_trip_object(Object::VideoSession(session.clone()))
    else {
        panic!("expected video session");
    };
    assert_eq!(decoded, session);
    assert_eq!(
        Object::VideoSession(decoded).kind(),
        lampas_core::ObjectKind::VideoSession
    );

    let h264_create = VideoH264ParametersCreate {
        max_sps_count: 4,
        max_pps_count: 8,
        add: VideoH264ParametersAdd {
            sps: Some(plain_blob(1, 16)),
            pps: Some(plain_blob(2, 8)),
        },
    };
    let h265_create = VideoH265ParametersCreate {
        max_vps_count: 2,
        max_sps_count: 4,
        max_pps_count: 8,
        add: VideoH265ParametersAdd {
            vps: Some(plain_blob(3, 24)),
            sps: Some(plain_blob(4, 32)),
            pps: Some(plain_blob(5, 8)),
        },
    };
    let av1_dictionary = VideoAv1Dictionary {
        sequence_header: Some(plain_blob(6, 12)),
        decoder_model: Some(plain_blob(7, 16)),
        operating_points: Some(plain_blob(8, 20)),
    };
    let parameters = VideoSessionParameters {
        session: id(93),
        template: Some(id(94)),
        flags: 0x1,
        quality_level: Some(2),
        quantization_map_texel_size: Some([16, 16]),
        decode_h264: Some(h264_create.clone()),
        decode_h265: Some(h265_create.clone()),
        decode_av1: Some(av1_dictionary.clone()),
        encode_h264: Some(h264_create),
        encode_h265: Some(h265_create),
        encode_av1: Some(av1_dictionary),
    };
    assert!(parameters.deep_bytes() > std::mem::size_of::<VideoSessionParameters>() as u64);
    let Object::VideoSessionParameters(decoded) =
        round_trip_object(Object::VideoSessionParameters(Box::new(parameters.clone())))
    else {
        panic!("expected video session parameters");
    };
    assert_eq!(*decoded, parameters);
    assert_eq!(
        Object::VideoSessionParameters(decoded).kind(),
        lampas_core::ObjectKind::VideoSessionParameters
    );
}

#[test]
fn video_commands_round_trip_all_entry_points() {
    let begin = VideoBeginCoding {
        flags: 0x2,
        session: id(93),
        parameters: Some(id(94)),
        reference_slots: vec![reference_slot(
            0,
            3,
            VideoDpbSlot::EncodeH264(plain_blob(1, 16)),
        )],
        rate_control: VideoRateControlState {
            rate_control: Some(VideoEncodeRateControl {
                flags: 0x1,
                rate_control_mode: 2,
                layers: vec![VideoRateControlLayer {
                    average_bitrate: 4_000_000,
                    max_bitrate: 8_000_000,
                    frame_rate_numerator: 60,
                    frame_rate_denominator: 1,
                    codec: Some(VideoRateControlLayerCodec::H264(
                        VideoRateControlLayerBounds {
                            use_min: true,
                            min_i: 10,
                            min_p: 12,
                            min_b: 14,
                            use_max: true,
                            max_i: 40,
                            max_p: 42,
                            max_b: 44,
                            use_max_frame_size: true,
                            frame_i: 1000,
                            frame_p: 800,
                            frame_b: 600,
                        },
                    )),
                }],
                virtual_buffer_size_in_ms: 1000,
                initial_virtual_buffer_size_in_ms: 500,
            }),
            h264: Some(VideoRateControl {
                flags: 0x4,
                gop_frame_count: 30,
                period: 60,
                consecutive_b_frame_count: 2,
                temporal_layer_count: 1,
            }),
            h265: None,
            av1: Some(VideoRateControl {
                flags: 0x8,
                gop_frame_count: 19,
                period: 38,
                consecutive_b_frame_count: 1,
                temporal_layer_count: 2,
            }),
        },
        gop_remaining: Some(VideoGopRemaining::H264 {
            use_remaining: true,
            i: 2,
            p: 3,
            b: 1,
        }),
    };
    let mut writer = Writer::new();
    writer.u8(tag::BEGIN_VIDEO_CODING);
    begin.encode_body(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::BeginVideoCoding { info } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*info, begin);
    assert!(!command.is_action());

    let control = VideoCodingControl {
        flags: 0x1,
        quality_level: Some(2),
        rate_control: VideoRateControlState {
            rate_control: None,
            h264: Some(VideoRateControl {
                flags: 0x4,
                gop_frame_count: 1,
                period: 2,
                consecutive_b_frame_count: 0,
                temporal_layer_count: 1,
            }),
            h265: None,
            av1: None,
        },
    };
    let mut writer = Writer::new();
    writer.u8(tag::CONTROL_VIDEO_CODING);
    control.encode_body(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::ControlVideoCoding { info } = &command else {
        panic!("unexpected command {command:?}");
    };
    assert_eq!(*info, control);
    assert!(!command.is_action());

    decode_command(
        VideoDecodePicture::H264(VideoDecodeH264Picture {
            std_picture: plain_blob(1, 40),
            slice_offsets: vec![0, 8, 16],
        }),
        Some(VideoInlineSessionParameters::H264 {
            sps: Some(plain_blob(2, 16)),
            pps: Some(plain_blob(3, 8)),
        }),
    );
    decode_command(
        VideoDecodePicture::H265(VideoDecodeH265Picture {
            std_picture: plain_blob(4, 48),
            slice_segment_offsets: vec![4, 12],
        }),
        Some(VideoInlineSessionParameters::H265 {
            vps: Some(plain_blob(5, 16)),
            sps: Some(plain_blob(6, 24)),
            pps: Some(plain_blob(7, 8)),
        }),
    );
    decode_command(
        VideoDecodePicture::Av1(VideoDecodeAv1Picture {
            std_picture: plain_blob(8, 56),
            reference_name_slot_indices: [0, 1, 2, 3, 4, 5, 6],
            frame_header_offset: 8,
            tile_offsets: vec![16, 24],
            tile_sizes: vec![8, 12],
        }),
        Some(VideoInlineSessionParameters::Av1 {
            sequence_header: Some(plain_blob(9, 12)),
        }),
    );
    decode_command(
        VideoDecodePicture::Vp9(VideoDecodeVp9Picture {
            std_picture: plain_blob(10, 32),
            reference_name_slot_indices: [0, 1, 2],
            uncompressed_header_offset: 4,
            compressed_header_offset: 8,
            tiles_offset: 16,
        }),
        None,
    );

    encode_command(
        VideoEncodePicture::H264(VideoEncodeH264Picture {
            std_picture: plain_blob(11, 36),
            generate_prefix_nalu: true,
            slices: vec![
                VideoEncodeH264Slice {
                    constant_qp: 26,
                    slice_header: plain_blob(12, 12),
                },
                VideoEncodeH264Slice {
                    constant_qp: 28,
                    slice_header: plain_blob(13, 16),
                },
            ],
        }),
        VideoDpbSlot::EncodeH264(plain_blob(14, 16)),
    );
    encode_command(
        VideoEncodePicture::H265(VideoEncodeH265Picture {
            std_picture: plain_blob(15, 44),
            slices: vec![VideoEncodeH265Slice {
                constant_qp: 30,
                slice_header: plain_blob(16, 20),
            }],
        }),
        VideoDpbSlot::EncodeH265(plain_blob(17, 16)),
    );
    encode_command(
        VideoEncodePicture::Av1(VideoEncodeAv1Picture {
            prediction_mode: 1,
            rate_control_group: 2,
            constant_q_index: 128,
            std_picture: plain_blob(18, 60),
            reference_name_slot_indices: [0, 1, 2, 3, 4, 5, 6],
            primary_reference_cdf_only: true,
            generate_obu_extension_header: false,
        }),
        VideoDpbSlot::EncodeAv1(plain_blob(19, 16)),
    );

    let mut writer = Writer::new();
    writer.u8(tag::END_VIDEO_CODING);
    writer.u32(0x3);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let command = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert!(matches!(command, Command::EndVideoCoding { flags: 0x3 }));
    assert!(!command.is_action());
}

#[test]
fn video_session_parameters_update_host_event_round_trips() {
    let event = HostEvent {
        sequence: 17,
        frame_index: 2,
        kind: HostEventKind::VideoSessionParametersUpdate {
            parameters: id(94),
            update: Box::new(VideoSessionParametersUpdate {
                update_sequence_count: 3,
                decode_h264: Some(VideoH264ParametersAdd {
                    sps: Some(plain_blob(1, 16)),
                    pps: Some(plain_blob(2, 8)),
                }),
                decode_h265: Some(VideoH265ParametersAdd {
                    vps: Some(plain_blob(3, 12)),
                    sps: Some(plain_blob(4, 20)),
                    pps: None,
                }),
                encode_h264: Some(VideoH264ParametersAdd {
                    sps: None,
                    pps: Some(plain_blob(5, 8)),
                }),
                encode_h265: None,
            }),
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
fn query_pool_video_encode_feedback_round_trips() {
    let pool = QueryPool {
        kind: QueryKind::VideoEncodeFeedback,
        query_type: 1_000_029_000,
        count: 4,
        statistics: 0,
        flags: 0x1,
        video_profile: Some(all_profiles().remove(1)),
        video_encode_feedback: Some(0x1 | 0x2 | 0x8 | 0x200),
        video_encode_per_partition_feedback: Some((4, 0x1 | 0x2 | 0x4)),
        performance_counters: Vec::new(),
        performance_queue_family: None,
        performance_passes: None,
    };
    assert_eq!(pool.counters(), 4);
    assert_eq!(
        pool.counter_names(),
        vec![
            "bitstream buffer offset".to_owned(),
            "bitstream bytes written".to_owned(),
            "average quantization".to_owned(),
            "picture partition count".to_owned(),
        ]
    );
    assert_eq!(pool.partition_capacity(), 12);
    assert_eq!(pool.result_counters(), 16);
    assert_eq!(
        pool.per_partition_counter_names(),
        vec![
            "status",
            "bitstream buffer offset",
            "bitstream bytes written",
        ]
    );
    assert_eq!(pool.picture_partition_count_counter(), Some(3));
    let layout = pool.result_layout(true, true);
    assert_eq!(layout.width, 8);
    assert_eq!(layout.primary, 4);
    assert_eq!(layout.counters, 16);
    assert!(layout.availability);
    assert_eq!(layout.slot(), 136);
    assert_eq!(layout.extent(2, 200), 336);
    assert_eq!(layout.raw_value_index(0), 0);
    assert_eq!(layout.raw_value_index(3), 3);
    assert_eq!(layout.raw_value_index(4), 5);
    assert_eq!(layout.raw_value_index(15), 16);
    assert_eq!(pool.result_layout(false, false).raw_value_index(4), 4);
    let Object::QueryPool(decoded) = round_trip_object(Object::QueryPool(pool.clone())) else {
        panic!("expected query pool");
    };
    assert_eq!(decoded.kind, QueryKind::VideoEncodeFeedback);
    assert_eq!(decoded.query_type, pool.query_type);
    assert_eq!(decoded.count, pool.count);
    assert_eq!(decoded.video_profile, pool.video_profile);
    assert_eq!(decoded.video_encode_feedback, pool.video_encode_feedback);
    assert_eq!(
        decoded.video_encode_per_partition_feedback,
        Some((4, 0x1 | 0x2 | 0x4))
    );
    assert_eq!(decoded.counters(), 4);
    assert_eq!(decoded.result_counters(), pool.result_counters());
    assert_eq!(decoded.counter_names(), pool.counter_names());
    let result = QueryResult::new(
        id(1),
        0,
        0,
        0,
        1,
        decoded.result_counters(),
        1.0,
        64,
        QueryOrigin::Application,
        (0..u64::from(decoded.result_counters())).collect(),
        Some(vec![true]),
        9,
    )
    .unwrap();
    assert_eq!(result.row(0).unwrap().len(), 16);
    assert_eq!(result.value(0, 15), Some(15));
    let mut writer = Writer::new();
    result.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded_result = QueryResult::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded_result.counters, 16);
    assert_eq!(decoded_result.values, result.values);
}

#[test]
fn buffer_and_image_round_trip_video_profiles() {
    let profiles = all_profiles();
    let buffer = Buffer {
        size: 4096,
        usage: 0x2000,
        usage_flags2: false,
        flags: 0,
        sharing_mode: 0,
        queue_families: Vec::new(),
        external_handle_types: 0,
        device_address_alignment: Some(0x10000),
        memory: MemoryBinding::default(),
        memory_group: None,
        video_profiles: profiles.clone(),
    };
    let Object::Buffer(decoded) = round_trip_object(Object::Buffer(buffer)) else {
        panic!("expected buffer");
    };
    assert_eq!(decoded.video_profiles, profiles);
    assert_eq!(decoded.device_address_alignment, Some(0x10000));

    let image = Image {
        video_profiles: profiles.clone(),
        ..sample_image()
    };
    let Object::Image(decoded) = round_trip_object(Object::Image(image)) else {
        panic!("expected image");
    };
    assert_eq!(decoded.video_profiles, profiles);
}
