use crate::d3d12_support::{
    barrier, buffer_desc, create_command_queue, create_device, create_factory,
    create_render_target_views, create_swapchain, set_name, swapchain_targets,
};
use crate::support::{Window, pump_messages, running};
use std::mem::{ManuallyDrop, size_of};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{BOOL, Interface};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const FRAMES: u32 = 2;
const BITSTREAM_BYTES: u64 = 1024 * 1024;
const RESOLVED_BYTES: u64 = 64 * 1024;

fn video_texture(
    device: &ID3D12Device,
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: u64::from(WIDTH),
        Height: HEIGHT,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            state,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} texture: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} texture missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn upload_nv12(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    allocator: &ID3D12CommandAllocator,
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    fence: &ID3D12Fence,
    event: windows::Win32::Foundation::HANDLE,
) -> Result<(), String> {
    let desc = unsafe { texture.GetDesc() };
    let mut layouts = [D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); 2];
    let mut rows = [0u32; 2];
    let mut row_sizes = [0u64; 2];
    let mut total = 0u64;
    unsafe {
        device.GetCopyableFootprints(
            &desc,
            0,
            2,
            0,
            Some(layouts.as_mut_ptr()),
            Some(rows.as_mut_ptr()),
            Some(row_sizes.as_mut_ptr()),
            Some(&mut total),
        );
    }
    if total == 0 || total == u64::MAX {
        return Err("NV12 copyable footprint size is invalid".to_owned());
    }
    let upload_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    let mut upload: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &upload_heap,
            D3D12_HEAP_FLAG_NONE,
            &buffer_desc(total, D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut upload,
        )
    }
    .map_err(|error| format!("NV12 upload buffer: {error}"))?;
    let upload = upload.ok_or_else(|| "NV12 upload buffer missing".to_owned())?;
    set_name(&upload, "encode-upload");
    let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
    unsafe {
        upload
            .Map(0, None, Some(&mut mapped))
            .map_err(|error| format!("NV12 upload map: {error}"))?;
        if mapped.is_null() {
            return Err("NV12 upload map returned null".to_owned());
        }
        let base = mapped.cast::<u8>();
        let luma = usize::try_from(layouts[0].Footprint.RowPitch)
            .ok()
            .and_then(|pitch| pitch.checked_mul(rows[0] as usize))
            .ok_or_else(|| "NV12 luma byte count overflow".to_owned())?;
        let chroma = usize::try_from(layouts[1].Footprint.RowPitch)
            .ok()
            .and_then(|pitch| pitch.checked_mul(rows[1] as usize))
            .ok_or_else(|| "NV12 chroma byte count overflow".to_owned())?;
        std::ptr::write_bytes(base.add(layouts[0].Offset as usize), 100, luma);
        std::ptr::write_bytes(base.add(layouts[1].Offset as usize), 128, chroma);
        upload.Unmap(0, None);
    }
    unsafe {
        allocator
            .Reset()
            .map_err(|error| format!("upload allocator reset: {error}"))?;
        list.Reset(allocator, None::<&ID3D12PipelineState>)
            .map_err(|error| format!("upload list reset: {error}"))?;
        list.ResourceBarrier(&[barrier(
            texture,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )]);
        for plane in 0..2u32 {
            let destination = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(texture.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: plane,
                },
            };
            let source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(upload.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: layouts[plane as usize],
                },
            };
            list.CopyTextureRegion(&destination, 0, 0, 0, &source, None);
        }
        list.ResourceBarrier(&[barrier(
            texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COMMON,
        )]);
        list.Close()
            .map_err(|error| format!("upload list close: {error}"))?;
    }
    let command_list: ID3D12CommandList = list
        .cast()
        .map_err(|error| format!("upload list cast: {error}"))?;
    unsafe {
        queue.ExecuteCommandLists(&[Some(command_list)]);
        queue
            .Signal(fence, 1)
            .map_err(|error| format!("upload signal: {error}"))?;
        if fence.GetCompletedValue() < 1 {
            fence
                .SetEventOnCompletion(1, event)
                .map_err(|error| format!("upload fence wait: {error}"))?;
            WaitForSingleObject(event, 20_000);
        }
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory = create_factory()?;
    let device = create_device()?;
    let video: ID3D12VideoDevice = device.cast().map_err(|error| {
        format!("video encode unsupported: ID3D12VideoDevice unavailable ({error})")
    })?;
    let video3: ID3D12VideoDevice3 = device.cast().map_err(|error| {
        format!("video encode unsupported: ID3D12VideoDevice3 unavailable ({error})")
    })?;

    let mut codec = D3D12_FEATURE_DATA_VIDEO_ENCODER_CODEC {
        NodeIndex: 0,
        Codec: D3D12_VIDEO_ENCODER_CODEC_H264,
        IsSupported: BOOL(0),
    };
    unsafe {
        video.CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_ENCODER_CODEC,
            (&mut codec as *mut D3D12_FEATURE_DATA_VIDEO_ENCODER_CODEC).cast(),
            size_of::<D3D12_FEATURE_DATA_VIDEO_ENCODER_CODEC>() as u32,
        )
    }
    .map_err(|error| format!("video encode unsupported: codec query failed ({error})"))?;
    if !codec.IsSupported.as_bool() {
        return Err("video encode unsupported: H.264 encoder is not available".to_owned());
    }

    let mut profile = D3D12_VIDEO_ENCODER_PROFILE_H264_MAIN;
    let profile_desc = D3D12_VIDEO_ENCODER_PROFILE_DESC {
        DataSize: size_of::<D3D12_VIDEO_ENCODER_PROFILE_H264>() as u32,
        Anonymous: D3D12_VIDEO_ENCODER_PROFILE_DESC_0 {
            pH264Profile: &mut profile,
        },
    };
    let mut level_min = D3D12_VIDEO_ENCODER_LEVELS_H264_1;
    let mut level_max = D3D12_VIDEO_ENCODER_LEVELS_H264_1;
    let mut profile_level = D3D12_FEATURE_DATA_VIDEO_ENCODER_PROFILE_LEVEL {
        NodeIndex: 0,
        Codec: D3D12_VIDEO_ENCODER_CODEC_H264,
        Profile: profile_desc,
        IsSupported: BOOL(0),
        MinSupportedLevel: D3D12_VIDEO_ENCODER_LEVEL_SETTING {
            DataSize: size_of::<D3D12_VIDEO_ENCODER_LEVELS_H264>() as u32,
            Anonymous: D3D12_VIDEO_ENCODER_LEVEL_SETTING_0 {
                pH264LevelSetting: &mut level_min,
            },
        },
        MaxSupportedLevel: D3D12_VIDEO_ENCODER_LEVEL_SETTING {
            DataSize: size_of::<D3D12_VIDEO_ENCODER_LEVELS_H264>() as u32,
            Anonymous: D3D12_VIDEO_ENCODER_LEVEL_SETTING_0 {
                pH264LevelSetting: &mut level_max,
            },
        },
    };
    unsafe {
        video.CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_ENCODER_PROFILE_LEVEL,
            (&mut profile_level as *mut D3D12_FEATURE_DATA_VIDEO_ENCODER_PROFILE_LEVEL).cast(),
            size_of::<D3D12_FEATURE_DATA_VIDEO_ENCODER_PROFILE_LEVEL>() as u32,
        )
    }
    .map_err(|error| format!("video encode unsupported: profile query failed ({error})"))?;
    if !profile_level.IsSupported.as_bool() {
        return Err("video encode unsupported: H.264 Main profile is not supported".to_owned());
    }

    let mut input_format = D3D12_FEATURE_DATA_VIDEO_ENCODER_INPUT_FORMAT {
        NodeIndex: 0,
        Codec: D3D12_VIDEO_ENCODER_CODEC_H264,
        Profile: profile_desc,
        Format: DXGI_FORMAT_NV12,
        IsSupported: BOOL(0),
    };
    unsafe {
        video.CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_ENCODER_INPUT_FORMAT,
            (&mut input_format as *mut D3D12_FEATURE_DATA_VIDEO_ENCODER_INPUT_FORMAT).cast(),
            size_of::<D3D12_FEATURE_DATA_VIDEO_ENCODER_INPUT_FORMAT>() as u32,
        )
    }
    .map_err(|error| format!("video encode unsupported: input format query failed ({error})"))?;
    if !input_format.IsSupported.as_bool() {
        return Err("video encode unsupported: NV12 encoder input is not supported".to_owned());
    }

    let mut level = if level_max.0 < D3D12_VIDEO_ENCODER_LEVELS_H264_41.0 {
        level_max
    } else {
        D3D12_VIDEO_ENCODER_LEVELS_H264_41
    };
    let level_setting = D3D12_VIDEO_ENCODER_LEVEL_SETTING {
        DataSize: size_of::<D3D12_VIDEO_ENCODER_LEVELS_H264>() as u32,
        Anonymous: D3D12_VIDEO_ENCODER_LEVEL_SETTING_0 {
            pH264LevelSetting: &mut level,
        },
    };
    let resolution = D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC {
        Width: WIDTH,
        Height: HEIGHT,
    };
    let mut configuration = D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264 {
        ConfigurationFlags: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_FLAG_NONE,
        DirectModeConfig: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_DIRECT_MODES_DISABLED,
        DisableDeblockingFilterConfig:
            D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_SLICES_DEBLOCKING_MODE_0_ALL_LUMA_CHROMA_SLICE_BLOCK_EDGES_ALWAYS_FILTERED,
    };
    let configuration_desc = D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION {
        DataSize: size_of::<D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264>() as u32,
        Anonymous: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_0 {
            pH264Config: &mut configuration,
        },
    };
    let mut gop = D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_H264 {
        GOPLength: 30,
        PPicturePeriod: 1,
        pic_order_cnt_type: 2,
        log2_max_frame_num_minus4: 4,
        log2_max_pic_order_cnt_lsb_minus4: 4,
    };
    let gop_desc = D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE {
        DataSize: size_of::<D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_H264>() as u32,
        Anonymous: D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_0 {
            pH264GroupOfPictures: &mut gop,
        },
    };
    let mut cqp = D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP {
        ConstantQP_FullIntracodedFrame: 26,
        ConstantQP_InterPredictedFrame_PrevRefOnly: 28,
        ConstantQP_InterPredictedFrame_BiDirectionalRef: 30,
    };
    let rate_control = D3D12_VIDEO_ENCODER_RATE_CONTROL {
        Mode: D3D12_VIDEO_ENCODER_RATE_CONTROL_MODE_CQP,
        Flags: D3D12_VIDEO_ENCODER_RATE_CONTROL_FLAGS(0),
        ConfigParams: D3D12_VIDEO_ENCODER_RATE_CONTROL_CONFIGURATION_PARAMS {
            DataSize: size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP>() as u32,
            Anonymous: D3D12_VIDEO_ENCODER_RATE_CONTROL_CONFIGURATION_PARAMS_0 {
                pConfiguration_CQP: &mut cqp,
            },
        },
        TargetFrameRate: DXGI_RATIONAL {
            Numerator: 30,
            Denominator: 1,
        },
    };

    let mut requirements = D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOURCE_REQUIREMENTS {
        NodeIndex: 0,
        Codec: D3D12_VIDEO_ENCODER_CODEC_H264,
        Profile: profile_desc,
        InputFormat: DXGI_FORMAT_NV12,
        PictureTargetResolution: resolution,
        ..Default::default()
    };
    unsafe {
        video.CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_ENCODER_RESOURCE_REQUIREMENTS,
            (&mut requirements as *mut D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOURCE_REQUIREMENTS)
                .cast(),
            size_of::<D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOURCE_REQUIREMENTS>() as u32,
        )
    }
    .map_err(|error| {
        format!("video encode unsupported: resource requirements query failed ({error})")
    })?;
    if !requirements.IsSupported.as_bool() {
        return Err(
            "video encode unsupported: encoder resource requirements are not met".to_owned(),
        );
    }

    let mut suggested_profile = D3D12_VIDEO_ENCODER_PROFILE_H264_MAIN;
    let mut suggested_level = D3D12_VIDEO_ENCODER_LEVELS_H264_1;
    let mut limits = D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOLUTION_SUPPORT_LIMITS::default();
    let mut support = D3D12_FEATURE_DATA_VIDEO_ENCODER_SUPPORT {
        NodeIndex: 0,
        Codec: D3D12_VIDEO_ENCODER_CODEC_H264,
        InputFormat: DXGI_FORMAT_NV12,
        CodecConfiguration: configuration_desc,
        CodecGopSequence: gop_desc,
        RateControl: rate_control,
        IntraRefresh: D3D12_VIDEO_ENCODER_INTRA_REFRESH_MODE_NONE,
        SubregionFrameEncoding: D3D12_VIDEO_ENCODER_FRAME_SUBREGION_LAYOUT_MODE_FULL_FRAME,
        ResolutionsListCount: 1,
        pResolutionList: &resolution,
        MaxReferenceFramesInDPB: 1,
        ValidationFlags: Default::default(),
        SupportFlags: D3D12_VIDEO_ENCODER_SUPPORT_FLAGS(0),
        SuggestedProfile: D3D12_VIDEO_ENCODER_PROFILE_DESC {
            DataSize: size_of::<D3D12_VIDEO_ENCODER_PROFILE_H264>() as u32,
            Anonymous: D3D12_VIDEO_ENCODER_PROFILE_DESC_0 {
                pH264Profile: &mut suggested_profile,
            },
        },
        SuggestedLevel: D3D12_VIDEO_ENCODER_LEVEL_SETTING {
            DataSize: size_of::<D3D12_VIDEO_ENCODER_LEVELS_H264>() as u32,
            Anonymous: D3D12_VIDEO_ENCODER_LEVEL_SETTING_0 {
                pH264LevelSetting: &mut suggested_level,
            },
        },
        pResolutionDependentSupport: &mut limits,
    };
    unsafe {
        video.CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_ENCODER_SUPPORT,
            (&mut support as *mut D3D12_FEATURE_DATA_VIDEO_ENCODER_SUPPORT).cast(),
            size_of::<D3D12_FEATURE_DATA_VIDEO_ENCODER_SUPPORT>() as u32,
        )
    }
    .map_err(|error| format!("video encode unsupported: support query failed ({error})"))?;
    if !support
        .SupportFlags
        .contains(D3D12_VIDEO_ENCODER_SUPPORT_FLAG_GENERAL_SUPPORT_OK)
    {
        return Err(format!(
            "video encode unsupported: H.264 CQP encode rejected with validation flags {:#x}",
            support.ValidationFlags.0
        ));
    }
    println!(
        "video encode support flags={:#x} level={} subregions={}",
        support.SupportFlags.0, level.0, limits.MaxSubregionsNumber
    );

    let encoder_desc = D3D12_VIDEO_ENCODER_DESC {
        NodeMask: 0,
        Flags: D3D12_VIDEO_ENCODER_FLAG_NONE,
        EncodeCodec: D3D12_VIDEO_ENCODER_CODEC_H264,
        EncodeProfile: profile_desc,
        InputFormat: DXGI_FORMAT_NV12,
        CodecConfiguration: configuration_desc,
        MaxMotionEstimationPrecision: D3D12_VIDEO_ENCODER_MOTION_ESTIMATION_PRECISION_MODE_MAXIMUM,
    };
    let encoder: ID3D12VideoEncoder = unsafe { video3.CreateVideoEncoder(&encoder_desc) }
        .map_err(|error| format!("video encoder: {error}"))?;
    let heap_desc = D3D12_VIDEO_ENCODER_HEAP_DESC {
        NodeMask: 0,
        Flags: D3D12_VIDEO_ENCODER_HEAP_FLAGS(0),
        EncodeCodec: D3D12_VIDEO_ENCODER_CODEC_H264,
        EncodeProfile: profile_desc,
        EncodeLevel: level_setting,
        ResolutionsListCount: 1,
        pResolutionList: &resolution,
    };
    let encoder_heap: ID3D12VideoEncoderHeap = unsafe { video3.CreateVideoEncoderHeap(&heap_desc) }
        .map_err(|error| format!("video encoder heap: {error}"))?;

    let queue = create_command_queue(&device)?;
    let encode_queue_desc = D3D12_COMMAND_QUEUE_DESC {
        Type: D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE,
        ..Default::default()
    };
    let encode_queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&encode_queue_desc) }
        .map_err(|error| format!("video encode queue: {error}"))?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES)?;
    let targets = swapchain_targets(&swapchain3, FRAMES)?;
    let (_rtv_heap, rtvs) = create_render_target_views(&device, &targets)?;

    let input = video_texture(
        &device,
        DXGI_FORMAT_NV12,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "encode-input",
    )?;
    let reconstructed = video_texture(
        &device,
        DXGI_FORMAT_NV12,
        D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY | D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE,
        D3D12_RESOURCE_STATE_COMMON,
        "encode-reconstructed",
    )?;
    let bitstream = crate::d3d12_support::create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        BITSTREAM_BYTES,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "encode-bitstream",
    )?;
    let metadata_size = u64::from(requirements.MaxEncoderOutputMetadataBufferSize.max(4096));
    let hw_metadata = crate::d3d12_support::create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        metadata_size,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "encode-metadata",
    )?;
    let zero_immediates: Vec<D3D12_WRITEBUFFERIMMEDIATE_PARAMETER> = (0..metadata_size / 4)
        .map(|index| D3D12_WRITEBUFFERIMMEDIATE_PARAMETER {
            Dest: unsafe { hw_metadata.GetGPUVirtualAddress() } + index * 4,
            Value: 0,
        })
        .collect();
    let resolved = crate::d3d12_support::create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        RESOLVED_BYTES,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "encode-resolved",
    )?;

    let direct_allocator: ID3D12CommandAllocator =
        unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
            .map_err(|error| format!("direct allocator: {error}"))?;
    let direct_list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &direct_allocator,
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("direct list: {error}"))?;
    unsafe { direct_list.Close() }.map_err(|error| format!("direct list close: {error}"))?;
    let encode_allocator: ID3D12CommandAllocator =
        unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE) }
            .map_err(|error| format!("encode allocator: {error}"))?;
    let encode_list: ID3D12VideoEncodeCommandList2 = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE,
            &encode_allocator,
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("encode list: {error}"))?;
    unsafe { encode_list.Close() }.map_err(|error| format!("encode list close: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let encode_fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("encode fence: {error}"))?;
    let event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("event: {error}"))?;

    upload_nv12(
        &device,
        &queue,
        &direct_allocator,
        &direct_list,
        &input,
        &fence,
        event,
    )?;
    let mut fence_value = 1u64;
    let mut encode_fence_value = 0u64;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        unsafe {
            encode_allocator
                .Reset()
                .map_err(|error| format!("encode allocator reset: {error}"))?;
            encode_list
                .Reset(&encode_allocator)
                .map_err(|error| format!("encode list reset: {error}"))?;
            encode_list.ResourceBarrier(&[
                barrier(
                    &input,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_READ,
                ),
                barrier(
                    &reconstructed,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                ),
                barrier(
                    &bitstream,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                ),
                barrier(
                    &hw_metadata,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                ),
            ]);
            let mut picture = D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264 {
                Flags: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_FLAG_NONE,
                FrameType: D3D12_VIDEO_ENCODER_FRAME_TYPE_H264_IDR_FRAME,
                pic_parameter_set_id: 0,
                idr_pic_id: 0,
                PictureOrderCountNumber: 0,
                FrameDecodingOrderNumber: 0,
                TemporalLayerIndex: 0,
                ..Default::default()
            };
            let input_arguments = D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS {
                SequenceControlDesc: D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_DESC {
                    Flags: D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_FLAG_NONE,
                    IntraRefreshConfig: D3D12_VIDEO_ENCODER_INTRA_REFRESH {
                        Mode: D3D12_VIDEO_ENCODER_INTRA_REFRESH_MODE_NONE,
                        IntraRefreshDuration: 0,
                    },
                    RateControl: rate_control,
                    PictureTargetResolution: resolution,
                    SelectedLayoutMode: D3D12_VIDEO_ENCODER_FRAME_SUBREGION_LAYOUT_MODE_FULL_FRAME,
                    FrameSubregionsLayoutData: Default::default(),
                    CodecGopSequence: gop_desc,
                },
                PictureControlDesc: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_DESC {
                    IntraRefreshFrameIndex: 0,
                    Flags: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_FLAG_USED_AS_REFERENCE_PICTURE,
                    PictureControlCodecData: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA {
                        DataSize: size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264>()
                            as u32,
                        Anonymous: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_0 {
                            pH264PicData: &mut picture,
                        },
                    },
                    ReferenceFrames: Default::default(),
                },
                pInputFrame: ManuallyDrop::new(Some(input.clone())),
                InputFrameSubresource: 0,
                CurrentFrameBitstreamMetadataSize: 0,
            };
            let output_arguments = D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS {
                Bitstream: D3D12_VIDEO_ENCODER_COMPRESSED_BITSTREAM {
                    pBuffer: ManuallyDrop::new(Some(bitstream.clone())),
                    FrameStartOffset: 0,
                },
                ReconstructedPicture: D3D12_VIDEO_ENCODER_RECONSTRUCTED_PICTURE {
                    pReconstructedPicture: ManuallyDrop::new(Some(reconstructed.clone())),
                    ReconstructedPictureSubresource: 0,
                },
                EncoderOutputMetadata: D3D12_VIDEO_ENCODER_ENCODE_OPERATION_METADATA_BUFFER {
                    pBuffer: ManuallyDrop::new(Some(hw_metadata.clone())),
                    Offset: 0,
                },
            };
            encode_list.EncodeFrame(&encoder, &encoder_heap, &input_arguments, &output_arguments);
            encode_list.ResourceBarrier(&[
                barrier(
                    &hw_metadata,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_READ,
                ),
                barrier(
                    &resolved,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                ),
            ]);
            let resolve_input = D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS {
                EncoderCodec: D3D12_VIDEO_ENCODER_CODEC_H264,
                EncoderProfile: profile_desc,
                EncoderInputFormat: DXGI_FORMAT_NV12,
                EncodedPictureEffectiveResolution: resolution,
                HWLayoutMetadata: D3D12_VIDEO_ENCODER_ENCODE_OPERATION_METADATA_BUFFER {
                    pBuffer: ManuallyDrop::new(Some(hw_metadata.clone())),
                    Offset: 0,
                },
            };
            let resolve_output = D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS {
                ResolvedLayoutMetadata: D3D12_VIDEO_ENCODER_ENCODE_OPERATION_METADATA_BUFFER {
                    pBuffer: ManuallyDrop::new(Some(resolved.clone())),
                    Offset: 0,
                },
            };
            encode_list.ResolveEncoderOutputMetadata(&resolve_input, &resolve_output);
            encode_list.ResourceBarrier(&[
                barrier(
                    &resolved,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                    D3D12_RESOURCE_STATE_COMMON,
                ),
                barrier(
                    &hw_metadata,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_READ,
                    D3D12_RESOURCE_STATE_COMMON,
                ),
                barrier(
                    &bitstream,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                    D3D12_RESOURCE_STATE_COMMON,
                ),
                barrier(
                    &reconstructed,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE,
                    D3D12_RESOURCE_STATE_COMMON,
                ),
                barrier(
                    &input,
                    D3D12_RESOURCE_STATE_VIDEO_ENCODE_READ,
                    D3D12_RESOURCE_STATE_COMMON,
                ),
            ]);
            for chunk in zero_immediates.chunks(4096) {
                encode_list.WriteBufferImmediate(chunk.len() as u32, chunk.as_ptr(), None);
            }
            encode_list
                .Close()
                .map_err(|error| format!("encode list close: {error}"))?;
        }
        let encode_command_list: ID3D12CommandList = encode_list
            .cast()
            .map_err(|error| format!("encode list cast: {error}"))?;
        encode_fence_value += 1;
        unsafe {
            encode_queue.ExecuteCommandLists(&[Some(encode_command_list)]);
            encode_queue
                .Signal(&encode_fence, encode_fence_value)
                .map_err(|error| format!("encode signal: {error}"))?;
            if encode_fence.GetCompletedValue() < encode_fence_value {
                encode_fence
                    .SetEventOnCompletion(encode_fence_value, event)
                    .map_err(|error| format!("encode fence wait: {error}"))?;
                WaitForSingleObject(event, 20_000);
            }
        }

        let index = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
        let color = if frames == 0 {
            [0.25f32, 0.5, 0.75, 1.0]
        } else {
            [0.75f32, 0.5, 0.25, 1.0]
        };
        unsafe {
            direct_allocator
                .Reset()
                .map_err(|error| format!("direct allocator reset: {error}"))?;
            direct_list
                .Reset(&direct_allocator, None::<&ID3D12PipelineState>)
                .map_err(|error| format!("direct list reset: {error}"))?;
            direct_list.ResourceBarrier(&[barrier(
                &targets[index],
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            direct_list.ClearRenderTargetView(rtvs[index], &color, None);
            direct_list.ResourceBarrier(&[barrier(
                &targets[index],
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            )]);
            direct_list
                .Close()
                .map_err(|error| format!("direct list close: {error}"))?;
        }
        let command_list: ID3D12CommandList = direct_list
            .cast()
            .map_err(|error| format!("direct list cast: {error}"))?;
        fence_value += 1;
        unsafe {
            queue.ExecuteCommandLists(&[Some(command_list)]);
            queue
                .Signal(&fence, fence_value)
                .map_err(|error| format!("signal: {error}"))?;
            if fence.GetCompletedValue() < fence_value {
                fence
                    .SetEventOnCompletion(fence_value, event)
                    .map_err(|error| format!("fence wait: {error}"))?;
                WaitForSingleObject(event, 20_000);
            }
            let result = swapchain3.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        let _ = CloseHandle(event);
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
