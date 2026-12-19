use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::d3d11::{self, Capture};
use lampas_direct3d::file::{Error, write as write12};
use lampas_format::Verification;
use lampas_image::ImageAspect;
use lampas_model::ContentStage;
use lampas_model::direct3d as md12;
use lampas_model::direct3d11 as md;

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lampas-direct3d11-file-{name}-{}-{sequence}",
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

fn records() -> Vec<md::Record> {
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xb000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 16,
                    usage: 0,
                    bind_flags: 4,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: Some(vec![1, 2, 3, 4]),
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 4,
                    height: 4,
                    mip_levels: 2,
                    array_size: 2,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 0x28,
                    cpu_access_flags: 0,
                    misc_flags: 0,

                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::View {
            id: id(3),
            view: md::View {
                resource: id(2),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc {
                    format: 28,
                    dimension: 4,
                    mip_slice: 0,
                    ..Default::default()
                },
            },
        },
        md::Record::Query {
            id: id(30),
            desc: md::QueryDesc {
                query: 4,
                misc_flags: 0,
                context_type: 0,
            },
            predicate: false,
        },
        md::Record::CommandList {
            id: id(31),
            list: md::CommandList {
                origin: 7,
                restore_state: false,
                commands: vec![md::Command::ClearState],
            },
        },
        md::Record::Swapchain {
            id: id(4),
            swapchain: md::SwapchainDesc {
                width: 4,
                height: 4,
                format: 28,
                stereo: false,
                sample_count: 1,
                sample_quality: 0,
                buffer_usage: 32,
                buffer_count: 2,
                scaling: 0,
                swap_effect: 0,
                alpha_mode: 0,
                flags: 0,
            },
        },
        md::Record::FrameBegin(2),
        md::Record::Commands {
            frame: 2,
            commands: vec![
                md::Command::ClearRenderTargetView {
                    view: id(3),
                    color: [0.5, 0.25, 0.125, 1.0],
                },
                md::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
            ],
        },
        md::Record::Present {
            frame: 2,
            present: md::Present {
                swapchain: id(4),
                image_index: 0,
                image: id(2),
                sync_interval: 0,
                flags: 0,
            },
        },
        md::Record::FrameEnd(2),
        md::Record::Content {
            frame: 2,
            stage: ContentStage::Start,
            resource: id(2),
            data: vec![1; 4 * 4 * 4 * 2 + 2 * 2 * 4 * 2],
        },
        md::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![2; 4 * 4 * 4 * 2 + 2 * 2 * 4 * 2],
        },
    ]
}

#[test]
fn direct3d11_capture_file_round_trips_and_summarizes() {
    let scratch = Scratch::new("roundtrip");
    let path = scratch.file("capture");
    d3d11::write(&path, &records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.info.as_ref().unwrap().feature_level, 0xb000);
    assert_eq!(capture.device.as_ref().unwrap().adapter_luid, 3);
    assert_eq!(capture.resources.len(), 2);
    assert_eq!(capture.views.len(), 1);
    assert_eq!(capture.queries.len(), 1);
    assert_eq!(capture.command_lists.len(), 1);
    assert_eq!(capture.swapchains.len(), 1);
    assert_eq!(capture.frame_indices(), vec![2]);
    assert_eq!(capture.select_frame(None).unwrap(), 2);
    assert_eq!(capture.select_frame(Some(2)).unwrap(), 2);
    assert!(matches!(
        capture.select_frame(Some(9)),
        Err(Error::MissingFrame { frame: 9 })
    ));
    assert_eq!(capture.presented_image(2), Some(id(2)));
    let entry = capture.frames.get(&2).unwrap();
    assert_eq!(entry.commands.len(), 2);
    assert_eq!(capture.content(2, id(2), ContentStage::End).unwrap()[0], 2);
    assert_eq!(
        d3d11::canonical_size(&capture.resource(id(2)).unwrap().resource).unwrap(),
        (4 * 4 * 4 + 2 * 2 * 4) * 2
    );
    let summary = d3d11::summary(&capture);
    assert!(summary.contains("graphics Direct3D 11"));
    assert!(summary.contains("queries 1"));
    assert!(summary.contains("commandLists 1"));
    assert!(summary.contains("frame 2 commands 2"));
    assert!(summary.contains("present 4 image 2"));
    let valid = d3d11::validate_text(&capture);
    assert!(valid.contains("api Direct3D 11"));
    assert!(valid.contains("resources 2"));
    assert!(valid.contains("queries 1"));
    assert!(valid.contains("commandLists 1"));
}

#[test]
fn direct3d11_capture_file_reuses_start_content_and_reports_stats() {
    let scratch = Scratch::new("reuse");
    let mut records = records();
    records.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 2,
                stage: ContentStage::End,
                resource,
                ..
            } if *resource == id(2)
        )
    });
    let stats = lampas_model::ContentCaptureStats {
        captured: 1,
        captured_bytes: 160,
        skipped: 1,
        skipped_bytes: 16,
        reused: 1,
        reused_bytes: 160,
    };
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::End,
        resource: id(2),
        source: lampas_model::ContentSource::new(2, ContentStage::Start),
    }));
    records.push(md::Record::ContentStats { frame: 2, stats });
    let path = scratch.file("reuse");
    d3d11::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(
        capture.content(2, id(2), ContentStage::End).unwrap(),
        vec![1u8; 160].as_slice()
    );
    assert!(
        !capture
            .contents
            .contains_key(&(2, id(2), ContentStage::End))
    );
    assert!(d3d11::content_end_resources(&capture, 2).contains(&id(2)));
    assert_eq!(capture.content_stats.get(&2), Some(&stats));
    let text = d3d11::summary(&capture);
    assert!(
        text.contains(
            "contentCapture captured=1 capturedBytes=160 skipped=1 skippedBytes=16 reused=1 reusedBytes=160"
        ),
        "{text}"
    );
    assert!(
        text.contains("contentDedup blocks=1 references=1 reusedBlocks=0 rawBytes=160 storedBytes=160 savedBytes=0"),
        "{text}"
    );
    let validated = d3d11::validate_text(&capture);
    assert!(
        validated.contains(
            "contentCapture captured=1 capturedBytes=160 skipped=1 skippedBytes=16 reused=1 reusedBytes=160"
        ),
        "{validated}"
    );
    assert!(
        validated.contains("contentDedup blocks=1 references=1 reusedBlocks=0 rawBytes=160 storedBytes=160 savedBytes=0"),
        "{validated}"
    );
    let mut invalid = records;
    invalid.push(md::Record::ContentStats {
        frame: 2,
        stats: lampas_model::ContentCaptureStats {
            captured: 1,
            captured_bytes: 160,
            skipped: 0,
            skipped_bytes: 0,
            reused: 2,
            reused_bytes: 320,
        },
    });
    let invalid_path = scratch.file("invalid-stats");
    d3d11::write(&invalid_path, &invalid).unwrap();
    let Err(error) = Capture::load(&invalid_path, Verification::Complete) else {
        panic!("inconsistent content statistics must be rejected");
    };
    assert!(
        error.to_string().contains("content capture statistics"),
        "{error}"
    );
}

#[test]
fn direct3d11_capture_file_round_trips_video_objects_and_commands() {
    let scratch = Scratch::new("video");
    let path = scratch.file("capture");
    let mut records = records();
    records.extend([
        md::Record::Video {
            id: id(60),
            object: md::VideoObject::Decoder {
                desc: md::VideoDecoderDesc {
                    guid: [1; 16],
                    sample_width: 16,
                    sample_height: 8,
                    output_format: 103,
                },
                config: md::VideoDecoderConfig {
                    bitstream_encryption: [0; 16],
                    mb_control_encryption: [0; 16],
                    residual_difference_encryption: [0; 16],
                    bitstream_raw: 1,
                    mb_control_raster_order: 0,
                    residual_difference_host: 0,
                    spatial_residual8: 0,
                    residual8_subtraction: 0,
                    spatial_host8_or9_clipping: 0,
                    spatial_residual_interleaved: 0,
                    intra_residual_unsigned: 0,
                    residual_difference_accelerator: 0,
                    host_inverse_scan: 0,
                    specific_idct: 0,
                    grouped_coefficients: 0,
                    min_render_target_buff_count: 0,
                    decoder_specific: 0,
                },
            },
        },
        md::Record::Video {
            id: id(61),
            object: md::VideoObject::ProcessorEnumerator(md::VideoProcessorContentDesc {
                input_frame_format: 0,
                input_frame_rate: md::Rational {
                    numerator: 30,
                    denominator: 1,
                },
                input_width: 16,
                input_height: 8,
                output_frame_rate: md::Rational {
                    numerator: 30,
                    denominator: 1,
                },
                output_width: 32,
                output_height: 16,
                usage: 0,
            }),
        },
        md::Record::Video {
            id: id(62),
            object: md::VideoObject::Processor {
                enumerator: id(61),
                rate_conversion_index: 0,
            },
        },
        md::Record::Video {
            id: id(63),
            object: md::VideoObject::DecoderOutputView {
                resource: id(2),
                desc: md::VideoDecoderOutputViewDesc {
                    decode_profile: [1; 16],
                    view_dimension: 1,
                    array_slice: 0,
                },
            },
        },
        md::Record::Video {
            id: id(64),
            object: md::VideoObject::ProcessorInputView {
                resource: id(2),
                enumerator: id(61),
                desc: md::VideoProcessorInputViewDesc {
                    fourcc: 0,
                    view_dimension: 1,
                    mip_slice: 0,
                    array_slice: 0,
                },
            },
        },
        md::Record::Video {
            id: id(65),
            object: md::VideoObject::ProcessorOutputView {
                resource: id(2),
                enumerator: id(61),
                desc: md::VideoProcessorOutputViewDesc {
                    view_dimension: 1,
                    mip_slice: 0,
                    first_array_slice: 0,
                    array_size: 0,
                },
            },
        },
        md::Record::Video {
            id: id(66),
            object: md::VideoObject::CryptoSession {
                crypto_type: [2; 16],
                decoder_profile: Some([1; 16]),
                key_exchange_type: [3; 16],
            },
        },
        md::Record::Video {
            id: id(67),
            object: md::VideoObject::AuthenticatedChannel { channel_type: 1 },
        },
        md::Record::Blocker("video blocker".to_owned()),
    ]);
    d3d11::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.video_objects.len(), 8);
    assert!(d3d11::summary(&capture).contains("video 8"));
    assert!(d3d11::validate_text(&capture).contains("video 8"));
}

#[test]
fn direct3d11_capture_file_rejects_dangling_video_references() {
    let scratch = Scratch::new("video-dangling");
    let path = scratch.file("capture");
    let mut records = records();
    records.push(md::Record::Video {
        id: id(70),
        object: md::VideoObject::Processor {
            enumerator: id(99),
            rate_conversion_index: 0,
        },
    });
    d3d11::write(&path, &records).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("video processor enumerator 99"));
}

#[test]
fn direct3d11_capture_overrides_start_content_and_checks_shape() {
    let scratch = Scratch::new("override");
    let path = scratch.file("override");
    d3d11::write(&path, &records()).unwrap();
    let mut capture = Capture::load(&path, Verification::Complete).unwrap();
    capture
        .override_start_content(2, id(1), vec![9; 16])
        .unwrap();
    assert_eq!(
        capture.content(2, id(1), ContentStage::Start).unwrap(),
        &vec![9; 16][..]
    );
    let error = capture
        .override_start_content(2, id(1), vec![9; 15])
        .unwrap_err();
    assert!(error.to_string().contains("expected 16"), "{error}");
    let error = capture
        .override_start_content(2, id(99), vec![0; 16])
        .unwrap_err();
    assert!(error.to_string().contains("resource 99"), "{error}");
    let error = capture
        .override_start_content(9, id(1), vec![0; 16])
        .unwrap_err();
    assert!(matches!(error, Error::MissingFrame { frame: 9 }));
}

#[test]
fn direct3d11_capture_file_round_trips_counters_context_states_fences_and_tile_operations() {
    let scratch = Scratch::new("extended");
    let path = scratch.file("capture");
    let mut records = records();
    records.extend([
        md::Record::Counter {
            id: id(40),
            desc: md::CounterDesc {
                counter: 0x4000_0000,
                misc_flags: 0,
            },
        },
        md::Record::ContextState {
            id: id(41),
            desc: md::ContextStateDesc {
                flags: 0,
                feature_levels: vec![0xb000],
                sdk_version: 7,
                emulated_interface: Some([1; 16]),
                chosen_feature_level: 0xb000,
            },
        },
        md::Record::Fence {
            id: id(42),
            desc: md::FenceDesc {
                initial_value: 3,
                flags: 0,
                shared: false,
            },
        },
        md::Record::TileOperation {
            frame: 0,
            operation: md::TileOperation::Update(md::TileMappingUpdate {
                resource: id(2),
                regions: vec![md::TileMappingRegion {
                    start: md::TileCoordinate {
                        x: 0,
                        y: 0,
                        z: 0,
                        subresource: 0,
                    },
                    size: md::TileRegionSize {
                        num_tiles: 1,
                        use_box: false,
                        width: 0,
                        height: 0,
                        depth: 0,
                    },
                }],
                tile_pool: Some(id(1)),
                ranges: vec![md::TileMappingRange {
                    flags: 0,
                    tile_pool_start_offset: 0,
                    tile_count: 1,
                }],
                flags: 0,
            }),
        },
    ]);
    d3d11::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.counters.len(), 1);
    assert_eq!(capture.context_states.len(), 1);
    assert_eq!(capture.fences.len(), 1);
    assert_eq!(capture.tile_operations.len(), 1);
    let summary = d3d11::summary(&capture);
    assert!(summary.contains("counters 1"), "{summary}");
    assert!(summary.contains("contextStates 1"), "{summary}");
    assert!(summary.contains("fences 1"), "{summary}");
    assert!(summary.contains("tileOperations 1"), "{summary}");
    let valid = d3d11::validate_text(&capture);
    assert!(valid.contains("counters 1"), "{valid}");
    assert!(valid.contains("contextStates 1"), "{valid}");
    assert!(valid.contains("fences 1"), "{valid}");
    assert!(valid.contains("tileOperations 1"), "{valid}");
}

#[test]
fn direct3d11_overrides_validate_shaders_and_event_content() {
    let scratch = Scratch::new("overrides");
    let path = scratch.file("overrides");
    let mut records = records();
    let mut shader_bytes = vec![0u8; 32];
    shader_bytes[..4].copy_from_slice(b"DXBC");
    records.push(md::Record::Shader {
        id: id(40),
        shader: md::Shader {
            stage: md::ShaderStage::Pixel,
            bytecode: shader_bytes.clone(),
            stream_output: None,
            class_linkage: None,
        },
    });
    d3d11::write(&path, &records).unwrap();
    let mut capture = Capture::load(&path, Verification::Complete).unwrap();
    let error = capture.override_shader(id(40), vec![0; 32]).unwrap_err();
    assert!(
        error.to_string().contains("not a DXBC container"),
        "{error}"
    );
    let error = capture.override_shader(id(40), vec![0; 8]).unwrap_err();
    assert!(
        error.to_string().contains("at least a 32 byte DXBC"),
        "{error}"
    );
    let error = capture.override_shader(id(99), vec![0; 32]).unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
    let mut replacement = vec![3u8; 32];
    replacement[..4].copy_from_slice(b"DXBC");
    capture
        .override_shader(id(40), replacement.clone())
        .unwrap();
    assert_eq!(capture.shaders[&id(40)].bytecode, replacement);
    let error = capture.override_shader(id(40), replacement).unwrap_err();
    assert!(error.to_string().contains("more than once"), "{error}");

    let texture_size = d3d11::canonical_size(&capture.resources[&id(2)].resource).unwrap() as usize;
    capture
        .override_event_content(2, 2, id(2), vec![9; texture_size])
        .unwrap();
    assert_eq!(capture.event_edits[&(2, 2, id(2))], vec![9; texture_size]);
    let error = capture
        .override_event_content(2, 2, id(2), vec![9; texture_size])
        .unwrap_err();
    assert!(error.to_string().contains("more than once"), "{error}");
    let error = capture
        .override_event_content(2, 2, id(2), vec![9; 3])
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains(&format!("expected {texture_size}")),
        "{error}"
    );
    let error = capture
        .override_event_content(2, 3, id(2), vec![9; texture_size])
        .unwrap_err();
    assert!(error.to_string().contains("does not exist"), "{error}");
    let error = capture
        .override_event_content(2, 1, id(99), vec![0; 16])
        .unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
}

#[test]
fn direct3d11_capture_file_rejects_tile_mappings_with_missing_resources() {
    let scratch = Scratch::new("missingmapping");
    let path = scratch.file("capture");
    let mut records = records();
    records.push(md::Record::TileOperation {
        frame: 0,
        operation: md::TileOperation::Copy(md::TileMappingCopy {
            destination: id(2),
            destination_coordinate: md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            },
            source: id(99),
            source_coordinate: md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            },
            region_size: md::TileRegionSize {
                num_tiles: 1,
                use_box: false,
                width: 0,
                height: 0,
                depth: 0,
            },
            flags: 0,
        }),
    });
    d3d11::write(&path, &records).unwrap();
    assert!(matches!(
        Capture::load(&path, Verification::Complete),
        Err(Error::MissingObject {
            kind: "resource",
            id: 99
        })
    ));
}

#[test]
fn direct3d11_capture_file_rejects_other_api() {
    let scratch = Scratch::new("wrongapi");
    let path = scratch.file("d3d12");
    write12(
        &path,
        &[
            md12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md12::Record::CaptureInfo(md12::CaptureInfo {
                tool_version: "0.1.0".to_owned(),
                feature_level: 0xc000,
                executable: "probe.exe".to_owned(),
                started_unix_seconds: 1,
                process_id: 2,
            }),
        ],
    )
    .unwrap();
    assert!(matches!(
        Capture::load(&path, Verification::Complete),
        Err(Error::UnexpectedApi {
            actual: GraphicsApi::Direct3D12,
            expected: GraphicsApi::Direct3D11
        })
    ));
}

#[test]
fn direct3d11_texture_layout_orders_layers_then_mips() {
    let desc = md::Texture2DDesc {
        width: 4,
        height: 4,
        mip_levels: 2,
        array_size: 2,
        format: 28,
        sample_count: 1,
        sample_quality: 0,
        usage: 0,
        bind_flags: 0x28,
        cpu_access_flags: 0,
        misc_flags: 0,

        layout: 0,
    };
    let kind = md::ResourceKind::Texture2D(desc);
    let slices = d3d11::resource_layout(&kind).unwrap();
    assert_eq!(slices.len(), 4);
    assert_eq!(slices[0].subresource, 0);
    assert_eq!(slices[0].mip, 0);
    assert_eq!(slices[0].layer, 0);
    assert_eq!(slices[0].len, 64);
    assert_eq!(slices[1].subresource, 1);
    assert_eq!(slices[1].mip, 1);
    assert_eq!(slices[1].len, 16);
    assert_eq!(slices[2].subresource, 2);
    assert_eq!(slices[2].layer, 1);
    assert_eq!(slices[2].offset, 80);
    assert_eq!(slices[3].offset, 144);
    assert_eq!(slices[3].offset + slices[3].len, 160);
    let mut data = vec![0u8; 160];
    data[5] = 7;
    let content = d3d11::resource_slices(&kind, &data).unwrap();
    assert_eq!(content.len(), 4);
    assert_eq!(content[0].1[5], 7);
    assert!(d3d11::resource_slices(&kind, &data[..159]).is_err());
    let multidimensional = md::ResourceDesc {
        kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
            mip_levels: 1,
            ..desc
        }),
        initial: None,
    };
    assert_eq!(d3d11::canonical_size(&multidimensional).unwrap(), 128);
}

#[test]
fn direct3d11_texture_layout_rejects_multisampling_and_unknown() {
    let msaa = md::Texture2DDesc {
        width: 4,
        height: 4,
        mip_levels: 1,
        array_size: 1,
        format: 28,
        sample_count: 4,
        sample_quality: 0,
        usage: 0,
        bind_flags: 0x20,
        cpu_access_flags: 0,
        misc_flags: 0,

        layout: 0,
    };
    assert!(d3d11::resource_layout(&md::ResourceKind::Texture2D(msaa)).is_err());
    let unknown = md::Texture2DDesc {
        format: 9999,
        sample_count: 1,
        ..msaa
    };
    assert!(d3d11::resource_layout(&md::ResourceKind::Texture2D(unknown)).is_err());
    let typeless = md::Texture2DDesc {
        format: 27,
        ..unknown
    };
    assert!(d3d11::resource_layout(&md::ResourceKind::Texture2D(typeless)).is_ok());
}

#[test]
fn direct3d11_one_and_three_dimensional_layouts_shrink_extents_and_mips() {
    use lampas_direct3d::layout::msaa_layout11;
    let texture1d = md::ResourceKind::Texture1D(md::Texture1DDesc {
        width: 5,
        mip_levels: 2,
        array_size: 2,
        format: 28,
        usage: 0,
        bind_flags: 8,
        cpu_access_flags: 0,
        misc_flags: 0,
    });
    let slices = d3d11::resource_layout(&texture1d).unwrap();
    assert_eq!(slices.len(), 4);
    assert_eq!(slices[0].subresource, 0);
    assert_eq!(slices[0].width, 5);
    assert_eq!(slices[0].height, 1);
    assert_eq!(slices[0].depth, 1);
    assert_eq!(slices[0].row_bytes, 20);
    assert_eq!(slices[0].len, 20);
    assert_eq!(slices[1].subresource, 1);
    assert_eq!(slices[1].width, 2);
    assert_eq!(slices[1].len, 8);
    assert_eq!(slices[2].subresource, 2);
    assert_eq!(slices[2].layer, 1);
    assert_eq!(slices[2].offset, 28);
    assert_eq!(slices[3].subresource, 3);
    assert_eq!(slices[3].offset, 48);
    assert_eq!(slices[3].offset + slices[3].len, 56);

    let texture3d = md::ResourceKind::Texture3D(md::Texture3DDesc {
        width: 4,
        height: 4,
        depth: 4,
        mip_levels: 3,
        format: 28,
        usage: 0,
        bind_flags: 8,
        cpu_access_flags: 0,
        misc_flags: 0,

        layout: 0,
    });
    let slices = d3d11::resource_layout(&texture3d).unwrap();
    assert_eq!(slices.len(), 3);
    assert_eq!(slices[0].subresource, 0);
    assert_eq!(
        (slices[0].width, slices[0].height, slices[0].depth),
        (4, 4, 4)
    );
    assert_eq!(slices[0].row_bytes, 16);
    assert_eq!(slices[0].rows, 4);
    assert_eq!(slices[0].len, 256);
    assert_eq!(
        (slices[1].width, slices[1].height, slices[1].depth),
        (2, 2, 2)
    );
    assert_eq!(slices[1].len, 32);
    assert_eq!(slices[2].len, 4);
    assert_eq!(slices[2].offset + slices[2].len, 292);
    let mut data = vec![0u8; 292];
    data[290] = 9;
    let content = d3d11::resource_slices(&texture3d, &data).unwrap();
    assert_eq!(content[2].1[2], 9);
    assert!(d3d11::resource_slices(&texture3d, &data[..291]).is_err());

    let color_msaa = md::Texture2DDesc {
        width: 4,
        height: 4,
        mip_levels: 1,
        array_size: 2,
        format: 28,
        sample_count: 2,
        sample_quality: 0,
        usage: 0,
        bind_flags: 32,
        cpu_access_flags: 0,
        misc_flags: 0,

        layout: 0,
    };
    let layout = msaa_layout11(&color_msaa).unwrap();
    assert_eq!(layout.planes.len(), 1);
    assert_eq!(layout.slices.len(), 4);
    assert_eq!(layout.total_bytes, 256);
    assert_eq!(layout.slices[0].row_bytes, 16);
    assert_eq!(layout.slices[3].offset, 192);

    let depth_msaa = md::Texture2DDesc {
        format: 45,
        sample_count: 4,
        array_size: 1,
        bind_flags: 64,
        ..color_msaa
    };
    let layout = msaa_layout11(&depth_msaa).unwrap();
    assert_eq!(layout.planes.len(), 2);
    assert_eq!(layout.slices.len(), 8);
    assert_eq!(layout.total_bytes, 320);
    assert_eq!(layout.planes[0].element_bytes, 4);
    assert_eq!(layout.planes[1].element_bytes, 1);
    let resource = md::ResourceDesc {
        kind: md::ResourceKind::Texture2D(depth_msaa),
        initial: None,
    };
    assert_eq!(d3d11::canonical_size(&resource).unwrap(), 320);
}

#[test]
fn direct3d11_planar_layout_packs_planes_and_layers() {
    let base = md::Texture2DDesc {
        width: 4,
        height: 4,
        mip_levels: 1,
        array_size: 1,
        format: 103,
        sample_count: 1,
        sample_quality: 0,
        usage: 0,
        bind_flags: 0x20,
        cpu_access_flags: 0,
        misc_flags: 0,

        layout: 0,
    };
    let kind = md::ResourceKind::Texture2D(base);
    let layout = d3d11::planar_layout(&kind).unwrap().unwrap();
    assert_eq!(layout.total_bytes, 24);
    assert_eq!(layout.planes.len(), 2);
    assert_eq!(layout.planes[0].aspect, ImageAspect::Plane0);
    assert_eq!(layout.planes[0].row_bytes, 4);
    assert_eq!(layout.planes[0].rows, 4);
    assert_eq!(layout.planes[1].aspect, ImageAspect::Plane1);
    assert_eq!(layout.planes[1].row_bytes, 4);
    assert_eq!(layout.planes[1].rows, 2);
    assert_eq!(layout.slices[0].offset, 0);
    assert_eq!(layout.slices[0].len, 16);
    assert_eq!(layout.slices[1].offset, 16);
    assert_eq!(layout.slices[1].len, 8);
    assert_eq!(layout.native_pitch().unwrap(), 4);
    assert_eq!(layout.native_layer_size(4).unwrap(), 24);

    let resource = md::ResourceDesc {
        kind: kind.clone(),
        initial: None,
    };
    assert_eq!(d3d11::canonical_size(&resource).unwrap(), 24);
    assert!(d3d11::resource_layout(&kind).is_err());

    let mut canonical = vec![0u8; 24];
    let mut native = vec![0u8; 48];
    for row in 0..4usize {
        let value = row as u8;
        native[row * 8..row * 8 + 4].copy_from_slice(&[value, value + 1, value + 2, value + 3]);
    }
    for row in 0..2 {
        let start = (4 + row) * 8;
        native[start..start + 4].copy_from_slice(&[0x80 + row as u8, 0x90, 0xa0, 0xb0]);
    }
    layout.pack_layer(0, &native, 8, &mut canonical).unwrap();
    assert_eq!(&canonical[0..4], &[0, 1, 2, 3]);
    assert_eq!(&canonical[12..16], &[3, 4, 5, 6]);
    assert_eq!(&canonical[16..20], &[0x80, 0x90, 0xa0, 0xb0]);
    let mut unpacked = vec![0u8; 48];
    layout
        .unpack_layer(0, &canonical, 8, &mut unpacked)
        .unwrap();
    assert_eq!(&unpacked[0..4], &[0, 1, 2, 3]);
    assert_eq!(&unpacked[32..36], &[0x80, 0x90, 0xa0, 0xb0]);
    assert_eq!(&unpacked[5..8], &[0, 0, 0]);
    let layer = layout.pack_layer_subresource(0, &native, 8).unwrap();
    assert_eq!(layer, canonical);
    let mut unpacked_layer = vec![0u8; 48];
    layout
        .unpack_layer_subresource(0, &layer, 8, &mut unpacked_layer)
        .unwrap();
    assert_eq!(&unpacked_layer[40..44], &[0x81, 0x90, 0xa0, 0xb0]);

    let array_kind = md::ResourceKind::Texture2D(md::Texture2DDesc {
        array_size: 2,
        ..base
    });
    let array = d3d11::planar_layout(&array_kind).unwrap().unwrap();
    assert_eq!(array.total_bytes, 48);
    let offsets: Vec<u64> = array.slices.iter().map(|slice| slice.offset).collect();
    assert_eq!(offsets, vec![0, 16, 32, 40]);
    let layers: Vec<u32> = array.slices.iter().map(|slice| slice.layer).collect();
    assert_eq!(layers, vec![0, 1, 0, 1]);

    let p010 = d3d11::planar_layout(&md::ResourceKind::Texture2D(md::Texture2DDesc {
        format: 104,
        ..base
    }))
    .unwrap()
    .unwrap();
    assert_eq!(p010.total_bytes, 48);
    assert_eq!(p010.planes[0].row_bytes, 8);
    assert_eq!(p010.planes[1].row_bytes, 8);

    let odd = d3d11::planar_layout(&md::ResourceKind::Texture2D(md::Texture2DDesc {
        width: 5,
        height: 3,
        ..base
    }))
    .unwrap()
    .unwrap();
    assert_eq!(odd.total_bytes, 27);
    assert_eq!(odd.planes[0].row_bytes, 5);
    assert_eq!(odd.planes[0].rows, 3);
    assert_eq!(odd.planes[1].row_bytes, 6);
    assert_eq!(odd.planes[1].rows, 2);

    assert!(
        d3d11::planar_layout(&md::ResourceKind::Texture2D(md::Texture2DDesc {
            mip_levels: 2,
            ..base
        }))
        .is_err()
    );
    assert!(
        d3d11::planar_layout(&md::ResourceKind::Texture2D(md::Texture2DDesc {
            sample_count: 2,
            ..base
        }))
        .is_err()
    );
    assert!(
        d3d11::planar_layout(&md::ResourceKind::Texture2D(md::Texture2DDesc {
            format: 28,
            ..base
        }))
        .unwrap()
        .is_none()
    );
}

#[test]
fn direct3d11_capture_file_loads_device_removed_faults() {
    let scratch = Scratch::new("fault");
    let path = scratch.file("fault");
    let mut records = records();
    records.push(md::Record::Fault(lampas_model::direct3d::D3dFaultReport {
        frame: Some(2),
        event: None,
        operation: "Present".to_owned(),
        reason: 0x887A_0006_u32 as i32,
        device_state: 3,
        breadcrumbs: Vec::new(),
        page_fault: None,
        debug_messages: Vec::new(),
        call_stack: lampas_core::CallStack::default(),
    }));
    d3d11::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.faults.len(), 1);
    assert_eq!(capture.faults[0].operation, "Present");
    assert_eq!(capture.faults[0].reason, 0x887A_0006_u32 as i32);
    assert!(d3d11::summary(&capture).contains("faults 1"));
}

#[test]
fn direct3d11_capture_file_validates_tile_pool_resizes() {
    let scratch = Scratch::new("tileresize");
    let path = scratch.file("capture");
    let mut records = records();
    for record in &mut records {
        if let md::Record::Resource {
            id: resource_id,
            resource,
        } = record
            && *resource_id == id(1)
            && let md::ResourceKind::Buffer(buffer) = &mut resource.kind
        {
            buffer.byte_width = 65536;
            buffer.misc_flags = 0x20000;
            resource.initial = None;
        }
    }
    records.push(md::Record::TileOperation {
        frame: 0,
        operation: md::TileOperation::Resize {
            tile_pool: id(1),
            new_size: 131072,
        },
    });
    d3d11::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.tile_operations.len(), 1);

    let mut not_pool = records.clone();
    if let Some(md::Record::TileOperation { operation, .. }) = not_pool.last_mut() {
        *operation = md::TileOperation::Resize {
            tile_pool: id(2),
            new_size: 131072,
        };
    }
    let path = scratch.file("not-pool");
    d3d11::write(&path, &not_pool).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("not a tile pool"), "{error}");

    let mut bad_size = records;
    if let Some(md::Record::TileOperation { operation, .. }) = bad_size.last_mut() {
        *operation = md::TileOperation::Resize {
            tile_pool: id(1),
            new_size: 65537,
        };
    }
    let path = scratch.file("bad-size");
    d3d11::write(&path, &bad_size).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(
        error.to_string().contains("not a multiple of 65536"),
        "{error}"
    );
}

#[test]
fn direct3d11_capture_file_resolves_subresource_fragments_and_saves_storage() {
    let scratch = Scratch::new("subresource-fragments");
    let baseline = vec![7u8; 160];
    let changed_start = vec![9u8; 96];
    let changed_end = vec![8u8; 96];
    let resource = id(2);
    let prepare = |fragmented: bool| {
        let mut records = records();
        records.retain(|record| {
            !matches!(
                record,
                md::Record::Content {
                    frame: 2,
                    stage: ContentStage::Start | ContentStage::End,
                    resource: candidate,
                    ..
                } if *candidate == resource
            )
        });
        records.push(md::Record::FrameBegin(1));
        records.push(md::Record::FrameEnd(1));
        records.push(md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource,
            data: baseline.clone(),
        });
        if fragmented {
            records.push(md::Record::ContentPartReuse(
                lampas_model::ContentPartReuse {
                    frame: 2,
                    stage: ContentStage::Start,
                    resource,
                    offset: 0,
                    len: 64,
                    total: 160,
                    source: lampas_model::ContentSource::new(1, ContentStage::Start),
                },
            ));
            records.push(md::Record::ContentPart {
                frame: 2,
                stage: ContentStage::Start,
                resource,
                offset: 64,
                total: 160,
                data: changed_start.clone(),
            });
            records.push(md::Record::ContentPartReuse(
                lampas_model::ContentPartReuse {
                    frame: 2,
                    stage: ContentStage::End,
                    resource,
                    offset: 0,
                    len: 64,
                    total: 160,
                    source: lampas_model::ContentSource::new(2, ContentStage::Start),
                },
            ));
            records.push(md::Record::ContentPart {
                frame: 2,
                stage: ContentStage::End,
                resource,
                offset: 64,
                total: 160,
                data: changed_end.clone(),
            });
        } else {
            let mut start = baseline[..64].to_vec();
            start.extend_from_slice(&changed_start);
            let mut end = baseline[..64].to_vec();
            end.extend_from_slice(&changed_end);
            records.push(md::Record::Content {
                frame: 2,
                stage: ContentStage::Start,
                resource,
                data: start,
            });
            records.push(md::Record::Content {
                frame: 2,
                stage: ContentStage::End,
                resource,
                data: end,
            });
        }
        records
    };
    let fragment_path = scratch.file("subresource-fragments");
    let fragment_written = d3d11::write(&fragment_path, &prepare(true)).unwrap();
    let capture = Capture::load(&fragment_path, Verification::Complete).unwrap();
    let start = capture.content(2, resource, ContentStage::Start).unwrap();
    assert_eq!(&start[..64], &baseline[..64]);
    assert_eq!(&start[64..], changed_start.as_slice());
    let end = capture.content(2, resource, ContentStage::End).unwrap();
    assert_eq!(&end[..64], &baseline[..64]);
    assert_eq!(&end[64..], changed_end.as_slice());
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, resource, ContentStage::Start))
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, resource, ContentStage::End))
    );
    let ranges = d3d11::content_ranges(&capture.resource(resource).unwrap().resource).unwrap();
    assert_eq!(ranges.len(), 4);
    assert_eq!(ranges.iter().map(|range| range.len).sum::<u64>(), 160);
    let whole_path = scratch.file("whole-fragments");
    let whole_written = d3d11::write(&whole_path, &prepare(false)).unwrap();
    assert!(
        fragment_written.stats.stored_bytes < whole_written.stats.stored_bytes,
        "fragmented {} bytes, whole {} bytes",
        fragment_written.stats.stored_bytes,
        whole_written.stats.stored_bytes
    );
    let mut missing = prepare(true);
    missing.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource: candidate,
                ..
            } if *candidate == resource
        )
    });
    let missing_path = scratch.file("missing-fragment");
    d3d11::write(&missing_path, &missing).unwrap();
    let error = Capture::load(&missing_path, Verification::Complete).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("content fragment reuse source is missing"),
        "{error}"
    );
}

#[test]
fn direct3d11_capture_file_resolves_cross_frame_content_reuse_chains() {
    let scratch = Scratch::new("cross-frame-reuse");
    let mut records = records();
    records.push(md::Record::FrameBegin(1));
    records.push(md::Record::FrameEnd(1));
    records.push(md::Record::Content {
        frame: 1,
        stage: ContentStage::End,
        resource: id(1),
        data: vec![4; 16],
    });
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::Start,
        resource: id(1),
        source: lampas_model::ContentSource::new(1, ContentStage::End),
    }));
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::End,
        resource: id(1),
        source: lampas_model::ContentSource::new(2, ContentStage::Start),
    }));
    let path = scratch.file("cross-frame-reuse");
    d3d11::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(
        capture.content(2, id(1), ContentStage::Start),
        Some(&[4u8; 16][..])
    );
    assert_eq!(
        capture.content(2, id(1), ContentStage::End),
        Some(&[4u8; 16][..])
    );
    assert_eq!(
        capture.content_reuses_start,
        std::collections::BTreeSet::from([(2, id(1))])
    );
    assert!(d3d11::content_end_resources(&capture, 2).contains(&id(1)));
    let stats = d3d11::content_capture_stats(&capture);
    assert!(stats.reused >= 1 && stats.reused_bytes >= 16);

    let mut invalid = records.clone();
    invalid.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource,
                ..
            } if *resource == id(1)
        )
    });
    let path = scratch.file("cross-frame-invalid");
    d3d11::write(&path, &invalid).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("content reuse source is missing"),
        "{error}"
    );
}
