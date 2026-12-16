use std::ffi::c_void;
use std::mem::{align_of, offset_of, size_of};

use lampas_model::direct3d as md;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::{D3D12_COMMAND_LIST_TYPE, ID3D12CommandList_Vtbl};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_RATIONAL};
use windows::Win32::Media::MediaFoundation::{
    D3D12_VIDEO_DECODE_CONFIGURATION, D3D12_VIDEO_DECODER_DESC, D3D12_VIDEO_DECODER_HEAP_DESC,
    D3D12_VIDEO_FIELD_TYPE, D3D12_VIDEO_FRAME_CODED_INTERLACE_TYPE,
    D3D12_VIDEO_FRAME_STEREO_FORMAT, D3D12_VIDEO_MOTION_ESTIMATOR_DESC,
    D3D12_VIDEO_MOTION_ESTIMATOR_SEARCH_BLOCK_SIZE, D3D12_VIDEO_MOTION_ESTIMATOR_VECTOR_PRECISION,
    D3D12_VIDEO_MOTION_VECTOR_HEAP_DESC, D3D12_VIDEO_PROCESS_ALPHA_BLENDING,
    D3D12_VIDEO_PROCESS_ALPHA_FILL_MODE, D3D12_VIDEO_PROCESS_DEINTERLACE_FLAGS,
    D3D12_VIDEO_PROCESS_FILTER_FLAGS, D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1,
    D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC, D3D12_VIDEO_PROCESS_INPUT_STREAM_FLAGS,
    D3D12_VIDEO_PROCESS_INPUT_STREAM_RATE, D3D12_VIDEO_PROCESS_LUMA_KEY,
    D3D12_VIDEO_PROCESS_ORIENTATION, D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
    D3D12_VIDEO_PROCESS_TRANSFORM, D3D12_VIDEO_SIZE_RANGE, ID3D12VideoDecodeCommandList_Vtbl,
    ID3D12VideoDecodeCommandList1_Vtbl, ID3D12VideoDecodeCommandList2_Vtbl,
    ID3D12VideoDecodeCommandList3_Vtbl, ID3D12VideoDevice3_Vtbl, ID3D12VideoEncodeCommandList_Vtbl,
    ID3D12VideoEncodeCommandList1_Vtbl, ID3D12VideoEncodeCommandList2_Vtbl,
    ID3D12VideoEncodeCommandList3_Vtbl, ID3D12VideoProcessCommandList_Vtbl,
    ID3D12VideoProcessCommandList1_Vtbl, ID3D12VideoProcessCommandList2_Vtbl,
    ID3D12VideoProcessCommandList3_Vtbl,
};
use windows::core::GUID;

pub const IID_VIDEO_PROCESSOR2: GUID = GUID::from_u128(0xa24fdd6b_a2e2_41e4_9ea7_f435e4b03751);
pub const IID_VIDEO_DEVICE4: GUID = GUID::from_u128(0xe59ad09e_f1ae_42bb_8983_9f6e5586c4eb);
pub const IID_VIDEO_DEVICE5: GUID = GUID::from_u128(0xabbac731_6f08_4ff9_8c7c_404b4035bc5f);
pub const IID_VIDEO_DECODE_COMMAND_LIST4: GUID =
    GUID::from_u128(0xa9b3e23c_7d4f_4a90_b6e1_3c8a0f5714d2);
pub const IID_VIDEO_PROCESS_COMMAND_LIST4: GUID =
    GUID::from_u128(0xe7fc6a4b_8d2c_4e19_a5f3_7b91d0c28e56);
pub const IID_VIDEO_PROCESS_COMMAND_LIST5: GUID =
    GUID::from_u128(0x187116cc_73da_4a7e_b985_4366b4c7a30e);
pub const IID_VIDEO_ENCODE_COMMAND_LIST4: GUID =
    GUID::from_u128(0x69aeb5b7_55f2_4012_8b73_3a88d65a204c);
pub const IID_VIDEO_ENCODE_COMMAND_LIST5: GUID =
    GUID::from_u128(0x5d1a6fc3_b8e7_42a0_97d5_6e4c1f3a9b82);

pub const VIDEO_DEVICE3_SLOTS: usize = size_of::<ID3D12VideoDevice3_Vtbl>() / 8;
pub const VIDEO_DEVICE4_SLOTS: usize = VIDEO_DEVICE3_SLOTS + 1;
pub const VIDEO_DEVICE5_SLOTS: usize = VIDEO_DEVICE4_SLOTS + 1;
pub const VIDEO_DEVICE4_CREATE_ENCODER_HEAP1: usize = VIDEO_DEVICE3_SLOTS;
pub const VIDEO_DEVICE5_CREATE_PROCESSOR2: usize = VIDEO_DEVICE4_SLOTS;

pub const VIDEO_DECODE_LIST3_SLOTS: usize = size_of::<ID3D12VideoDecodeCommandList3_Vtbl>() / 8;
pub const VIDEO_DECODE_LIST4_SLOTS: usize = VIDEO_DECODE_LIST3_SLOTS + 2;
pub const VIDEO_DECODE_WAIT_BARRIER: usize = VIDEO_DECODE_LIST3_SLOTS;
pub const VIDEO_DECODE_SIGNAL_BARRIER: usize = VIDEO_DECODE_LIST3_SLOTS + 1;

pub const VIDEO_PROCESS_LIST3_SLOTS: usize = size_of::<ID3D12VideoProcessCommandList3_Vtbl>() / 8;
pub const VIDEO_PROCESS_LIST4_SLOTS: usize = VIDEO_PROCESS_LIST3_SLOTS + 2;
pub const VIDEO_PROCESS_LIST5_SLOTS: usize = VIDEO_PROCESS_LIST4_SLOTS + 1;
pub const VIDEO_PROCESS_WAIT_BARRIER: usize = VIDEO_PROCESS_LIST3_SLOTS;
pub const VIDEO_PROCESS_SIGNAL_BARRIER: usize = VIDEO_PROCESS_LIST3_SLOTS + 1;
pub const VIDEO_PROCESS_FRAMES2: usize = VIDEO_PROCESS_LIST4_SLOTS;

pub const VIDEO_ENCODE_LIST3_SLOTS: usize = size_of::<ID3D12VideoEncodeCommandList3_Vtbl>() / 8;
pub const VIDEO_ENCODE_LIST5_SLOTS: usize = VIDEO_ENCODE_LIST3_SLOTS + 5;
pub const VIDEO_ENCODE_BARRIER: usize = offset_of!(ID3D12VideoEncodeCommandList3_Vtbl, Barrier) / 8;
pub const VIDEO_ENCODE_WAIT_BARRIER: usize = VIDEO_ENCODE_LIST3_SLOTS + 3;
pub const VIDEO_ENCODE_SIGNAL_BARRIER: usize = VIDEO_ENCODE_LIST3_SLOTS + 4;
pub const VIDEO_ENCODE_ESTIMATE_MOTION: usize =
    offset_of!(ID3D12VideoEncodeCommandList_Vtbl, EstimateMotion) / 8;
pub const VIDEO_ENCODE_RESOLVE_MOTION_VECTOR_HEAP: usize =
    offset_of!(ID3D12VideoEncodeCommandList_Vtbl, ResolveMotionVectorHeap) / 8;
pub const VIDEO_ENCODE_WRITE_BUFFER_IMMEDIATE: usize =
    offset_of!(ID3D12VideoEncodeCommandList_Vtbl, WriteBufferImmediate) / 8;
pub const VIDEO_ENCODE_SET_SESSION: usize = offset_of!(
    ID3D12VideoEncodeCommandList_Vtbl,
    SetProtectedResourceSession
) / 8;
pub const VIDEO_ENCODE_FRAME: usize =
    offset_of!(ID3D12VideoEncodeCommandList2_Vtbl, EncodeFrame) / 8;
pub const VIDEO_ENCODE_RESOLVE_METADATA: usize = offset_of!(
    ID3D12VideoEncodeCommandList2_Vtbl,
    ResolveEncoderOutputMetadata
) / 8;
pub const VIDEO_ENCODE_INITIALIZE_EXTENSION: usize = offset_of!(
    ID3D12VideoEncodeCommandList1_Vtbl,
    InitializeExtensionCommand
) / 8;
pub const VIDEO_ENCODE_EXECUTE_EXTENSION: usize =
    offset_of!(ID3D12VideoEncodeCommandList1_Vtbl, ExecuteExtensionCommand) / 8;

pub const VIDEO_LIST_COMMON: usize = size_of::<ID3D12CommandList_Vtbl>() / 8;
pub const VIDEO_LIST_CLOSE: usize = offset_of!(ID3D12VideoDecodeCommandList_Vtbl, Close) / 8;
pub const VIDEO_LIST_RESET: usize = offset_of!(ID3D12VideoDecodeCommandList_Vtbl, Reset) / 8;
pub const VIDEO_LIST_CLEAR_STATE: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, ClearState) / 8;
pub const VIDEO_LIST_RESOURCE_BARRIER: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, ResourceBarrier) / 8;
pub const VIDEO_LIST_DISCARD_RESOURCE: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, DiscardResource) / 8;
pub const VIDEO_LIST_BEGIN_QUERY: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, BeginQuery) / 8;
pub const VIDEO_LIST_END_QUERY: usize = offset_of!(ID3D12VideoDecodeCommandList_Vtbl, EndQuery) / 8;
pub const VIDEO_LIST_RESOLVE_QUERY_DATA: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, ResolveQueryData) / 8;
pub const VIDEO_LIST_SET_PREDICATION: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, SetPredication) / 8;
pub const VIDEO_LIST_SET_MARKER: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, SetMarker) / 8;
pub const VIDEO_LIST_BEGIN_EVENT: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, BeginEvent) / 8;
pub const VIDEO_LIST_END_EVENT: usize = offset_of!(ID3D12VideoDecodeCommandList_Vtbl, EndEvent) / 8;
pub const VIDEO_LIST_WRITE_BUFFER_IMMEDIATE: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, WriteBufferImmediate) / 8;
pub const VIDEO_DECODE_FRAME: usize =
    offset_of!(ID3D12VideoDecodeCommandList_Vtbl, DecodeFrame) / 8;
pub const VIDEO_PROCESS_FRAMES: usize =
    offset_of!(ID3D12VideoProcessCommandList_Vtbl, ProcessFrames) / 8;
pub const VIDEO_DECODE_FRAME1: usize =
    offset_of!(ID3D12VideoDecodeCommandList1_Vtbl, DecodeFrame1) / 8;
pub const VIDEO_PROCESS_FRAMES1: usize =
    offset_of!(ID3D12VideoProcessCommandList1_Vtbl, ProcessFrames1) / 8;
pub const VIDEO_LIST_SET_SESSION: usize = offset_of!(
    ID3D12VideoDecodeCommandList2_Vtbl,
    SetProtectedResourceSession
) / 8;
pub const VIDEO_LIST_INITIALIZE_EXTENSION: usize = offset_of!(
    ID3D12VideoDecodeCommandList2_Vtbl,
    InitializeExtensionCommand
) / 8;
pub const VIDEO_LIST_EXECUTE_EXTENSION: usize =
    offset_of!(ID3D12VideoDecodeCommandList2_Vtbl, ExecuteExtensionCommand) / 8;
pub const VIDEO_LIST_BARRIER: usize = offset_of!(ID3D12VideoDecodeCommandList3_Vtbl, Barrier) / 8;

const _: () = {
    assert!(VIDEO_LIST_CLOSE == VIDEO_LIST_COMMON);
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, ResourceBarrier)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, ResourceBarrier)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, DiscardResource)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, DiscardResource)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, BeginQuery)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, BeginQuery)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, EndQuery)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, EndQuery)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, ResolveQueryData)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, ResolveQueryData)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, SetPredication)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, SetPredication)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, SetMarker)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, SetMarker)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, WriteBufferImmediate)
            == offset_of!(ID3D12VideoProcessCommandList_Vtbl, WriteBufferImmediate)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList1_Vtbl, DecodeFrame1)
            == offset_of!(ID3D12VideoProcessCommandList1_Vtbl, ProcessFrames1)
    );
    assert!(
        offset_of!(
            ID3D12VideoDecodeCommandList2_Vtbl,
            SetProtectedResourceSession
        ) == offset_of!(
            ID3D12VideoProcessCommandList2_Vtbl,
            SetProtectedResourceSession
        )
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList3_Vtbl, Barrier)
            == offset_of!(ID3D12VideoProcessCommandList3_Vtbl, Barrier)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, ResourceBarrier)
            == offset_of!(ID3D12VideoEncodeCommandList_Vtbl, ResourceBarrier)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, DiscardResource)
            == offset_of!(ID3D12VideoEncodeCommandList_Vtbl, DiscardResource)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, BeginQuery)
            == offset_of!(ID3D12VideoEncodeCommandList_Vtbl, BeginQuery)
    );
    assert!(
        offset_of!(ID3D12VideoDecodeCommandList_Vtbl, SetMarker)
            == offset_of!(ID3D12VideoEncodeCommandList_Vtbl, SetMarker)
    );
};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LutConfiguration {
    pub config_flags: u32,
    pub upsampled_chroma_input: i32,
    pub format_1dlut: u32,
    pub format_3dlut: u32,
    pub color_space_3dlut_output: i32,
    pub interpolation_3dlut: i32,
    pub dimension_3dlut: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ProcessTransformLut {
    pub configuration: LutConfiguration,
    pub update_flags: u32,
    pub csc_matrix: [[f32; 3]; 4],
    pub transform_1dlut: *mut c_void,
    pub subresource_1dlut: u32,
    pub input_spacing_1dlut: *mut c_void,
    pub subresource_input_spacing_1dlut: u32,
    pub transform_3dlut: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ProcessInputStreamDesc1 {
    pub base: D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
    pub configuration_lut: LutConfiguration,
}

#[repr(C)]
pub struct ProcessInputArguments2 {
    pub base: D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1,
    pub lut_mode: ProcessTransformLut,
}

const _: () = {
    assert!(
        offset_of!(ProcessInputStreamDesc1, configuration_lut)
            == size_of::<D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC>()
    );
    assert!(
        offset_of!(ProcessInputArguments2, lut_mode)
            == size_of::<D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1>()
    );
    assert!(size_of::<LutConfiguration>() == 28);
    assert!(align_of::<ProcessTransformLut>() == 8);
    assert!(align_of::<ProcessInputArguments2>() == 8);
};

pub fn rational_from_windows(value: DXGI_RATIONAL) -> md::VideoRational {
    md::VideoRational {
        numerator: value.Numerator,
        denominator: value.Denominator,
    }
}

pub fn rational_to_windows(value: md::VideoRational) -> DXGI_RATIONAL {
    DXGI_RATIONAL {
        Numerator: value.numerator,
        Denominator: value.denominator,
    }
}

pub fn size_range_from_windows(value: D3D12_VIDEO_SIZE_RANGE) -> md::VideoSizeRange {
    md::VideoSizeRange {
        max_width: value.MaxWidth,
        max_height: value.MaxHeight,
        min_width: value.MinWidth,
        min_height: value.MinHeight,
    }
}

pub fn size_range_to_windows(value: md::VideoSizeRange) -> D3D12_VIDEO_SIZE_RANGE {
    D3D12_VIDEO_SIZE_RANGE {
        MaxWidth: value.max_width,
        MaxHeight: value.max_height,
        MinWidth: value.min_width,
        MinHeight: value.min_height,
    }
}

fn guid_to_bytes(guid: GUID) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    unsafe {
        std::ptr::copy_nonoverlapping(
            std::ptr::from_ref(&guid).cast::<u8>(),
            bytes.as_mut_ptr(),
            16,
        );
    }
    bytes
}

fn guid_from_bytes(bytes: [u8; 16]) -> GUID {
    let mut guid = GUID::default();
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            std::ptr::from_mut(&mut guid).cast::<u8>(),
            16,
        );
    }
    guid
}

pub fn decode_configuration_from_windows(
    value: &D3D12_VIDEO_DECODE_CONFIGURATION,
) -> md::VideoDecodeConfiguration {
    md::VideoDecodeConfiguration {
        decode_profile: guid_to_bytes(value.DecodeProfile),
        bitstream_encryption: value.BitstreamEncryption.0,
        interlace_type: value.InterlaceType.0,
    }
}

pub fn decode_configuration_to_windows(
    value: &md::VideoDecodeConfiguration,
) -> D3D12_VIDEO_DECODE_CONFIGURATION {
    D3D12_VIDEO_DECODE_CONFIGURATION {
        DecodeProfile: guid_from_bytes(value.decode_profile),
        BitstreamEncryption:
            windows::Win32::Media::MediaFoundation::D3D12_BITSTREAM_ENCRYPTION_TYPE(
                value.bitstream_encryption,
            ),
        InterlaceType: D3D12_VIDEO_FRAME_CODED_INTERLACE_TYPE(value.interlace_type),
    }
}

pub fn decoder_desc_from_windows(value: &D3D12_VIDEO_DECODER_DESC) -> md::VideoDecoderDesc {
    md::VideoDecoderDesc {
        node_mask: value.NodeMask,
        configuration: decode_configuration_from_windows(&value.Configuration),
    }
}

pub fn decoder_desc_to_windows(value: &md::VideoDecoderDesc) -> D3D12_VIDEO_DECODER_DESC {
    D3D12_VIDEO_DECODER_DESC {
        NodeMask: value.node_mask,
        Configuration: decode_configuration_to_windows(&value.configuration),
    }
}

pub fn decoder_heap_desc_from_windows(
    value: &D3D12_VIDEO_DECODER_HEAP_DESC,
) -> md::VideoDecoderHeapDesc {
    md::VideoDecoderHeapDesc {
        node_mask: value.NodeMask,
        configuration: decode_configuration_from_windows(&value.Configuration),
        decode_width: value.DecodeWidth,
        decode_height: value.DecodeHeight,
        format: value.Format.0 as u32,
        frame_rate: rational_from_windows(value.FrameRate),
        bit_rate: value.BitRate,
        max_decode_picture_buffer_count: value.MaxDecodePictureBufferCount,
    }
}

pub fn decoder_heap_desc_to_windows(
    value: &md::VideoDecoderHeapDesc,
) -> D3D12_VIDEO_DECODER_HEAP_DESC {
    D3D12_VIDEO_DECODER_HEAP_DESC {
        NodeMask: value.node_mask,
        Configuration: decode_configuration_to_windows(&value.configuration),
        DecodeWidth: value.decode_width,
        DecodeHeight: value.decode_height,
        Format: DXGI_FORMAT(value.format as i32),
        FrameRate: rational_to_windows(value.frame_rate),
        BitRate: value.bit_rate,
        MaxDecodePictureBufferCount: value.max_decode_picture_buffer_count,
    }
}

pub fn motion_estimator_desc_from_windows(
    value: &D3D12_VIDEO_MOTION_ESTIMATOR_DESC,
) -> md::VideoMotionEstimatorDesc {
    md::VideoMotionEstimatorDesc {
        node_mask: value.NodeMask,
        input_format: value.InputFormat.0 as u32,
        block_size: value.BlockSize.0,
        precision: value.Precision.0,
        size_range: size_range_from_windows(value.SizeRange),
    }
}

pub fn motion_descs_to_windows(
    value: &md::VideoMotionEstimatorDesc,
) -> (
    D3D12_VIDEO_MOTION_ESTIMATOR_DESC,
    D3D12_VIDEO_MOTION_VECTOR_HEAP_DESC,
) {
    (
        D3D12_VIDEO_MOTION_ESTIMATOR_DESC {
            NodeMask: value.node_mask,
            InputFormat: DXGI_FORMAT(value.input_format as i32),
            BlockSize: D3D12_VIDEO_MOTION_ESTIMATOR_SEARCH_BLOCK_SIZE(value.block_size),
            Precision: D3D12_VIDEO_MOTION_ESTIMATOR_VECTOR_PRECISION(value.precision),
            SizeRange: size_range_to_windows(value.size_range),
        },
        D3D12_VIDEO_MOTION_VECTOR_HEAP_DESC {
            NodeMask: value.node_mask,
            InputFormat: DXGI_FORMAT(value.input_format as i32),
            BlockSize: D3D12_VIDEO_MOTION_ESTIMATOR_SEARCH_BLOCK_SIZE(value.block_size),
            Precision: D3D12_VIDEO_MOTION_ESTIMATOR_VECTOR_PRECISION(value.precision),
            SizeRange: size_range_to_windows(value.size_range),
        },
    )
}

pub fn lut_configuration_from_windows(
    value: &LutConfiguration,
) -> md::VideoLutTransformConfiguration {
    md::VideoLutTransformConfiguration {
        config_flags: value.config_flags,
        upsampled_chroma_input: value.upsampled_chroma_input,
        format_1dlut: value.format_1dlut,
        format_3dlut: value.format_3dlut,
        color_space_3dlut_output: value.color_space_3dlut_output,
        interpolation_3dlut: value.interpolation_3dlut,
        dimension_3dlut: value.dimension_3dlut,
    }
}

pub fn lut_configuration_to_windows(
    value: &md::VideoLutTransformConfiguration,
) -> LutConfiguration {
    LutConfiguration {
        config_flags: value.config_flags,
        upsampled_chroma_input: value.upsampled_chroma_input,
        format_1dlut: value.format_1dlut,
        format_3dlut: value.format_3dlut,
        color_space_3dlut_output: value.color_space_3dlut_output,
        interpolation_3dlut: value.interpolation_3dlut,
        dimension_3dlut: value.dimension_3dlut,
    }
}

fn luma_key_from_windows(value: D3D12_VIDEO_PROCESS_LUMA_KEY) -> md::VideoLumaKey {
    md::VideoLumaKey {
        enable: value.Enable.as_bool(),
        lower: value.Lower,
        upper: value.Upper,
    }
}

fn luma_key_to_windows(value: &md::VideoLumaKey) -> D3D12_VIDEO_PROCESS_LUMA_KEY {
    D3D12_VIDEO_PROCESS_LUMA_KEY {
        Enable: windows::core::BOOL::from(value.enable),
        Lower: value.lower,
        Upper: value.upper,
    }
}

pub fn process_input_desc_from_windows(
    value: &D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
) -> md::VideoProcessInputStreamDesc {
    md::VideoProcessInputStreamDesc {
        format: value.Format.0 as u32,
        color_space: value.ColorSpace.0,
        source_aspect_ratio: rational_from_windows(value.SourceAspectRatio),
        destination_aspect_ratio: rational_from_windows(value.DestinationAspectRatio),
        frame_rate: rational_from_windows(value.FrameRate),
        source_size_range: size_range_from_windows(value.SourceSizeRange),
        destination_size_range: size_range_from_windows(value.DestinationSizeRange),
        enable_orientation: value.EnableOrientation.as_bool(),
        filter_flags: value.FilterFlags.0 as u32,
        stereo_format: value.StereoFormat.0,
        field_type: value.FieldType.0,
        deinterlace_mode: value.DeinterlaceMode.0,
        enable_alpha_blending: value.EnableAlphaBlending.as_bool(),
        luma_key: luma_key_from_windows(value.LumaKey),
        num_past_frames: value.NumPastFrames,
        num_future_frames: value.NumFutureFrames,
        enable_auto_processing: value.EnableAutoProcessing.as_bool(),
        configuration_lut: md::VideoLutTransformConfiguration::default(),
    }
}

pub fn process_input_desc1_from_windows(
    value: &ProcessInputStreamDesc1,
) -> md::VideoProcessInputStreamDesc {
    let mut desc = process_input_desc_from_windows(&value.base);
    desc.configuration_lut = lut_configuration_from_windows(&value.configuration_lut);
    desc
}

pub fn process_input_desc_to_windows(
    value: &md::VideoProcessInputStreamDesc,
) -> D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC {
    D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC {
        Format: DXGI_FORMAT(value.format as i32),
        ColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
            value.color_space,
        ),
        SourceAspectRatio: rational_to_windows(value.source_aspect_ratio),
        DestinationAspectRatio: rational_to_windows(value.destination_aspect_ratio),
        FrameRate: rational_to_windows(value.frame_rate),
        SourceSizeRange: size_range_to_windows(value.source_size_range),
        DestinationSizeRange: size_range_to_windows(value.destination_size_range),
        EnableOrientation: windows::core::BOOL::from(value.enable_orientation),
        FilterFlags: D3D12_VIDEO_PROCESS_FILTER_FLAGS(value.filter_flags as i32),
        StereoFormat: D3D12_VIDEO_FRAME_STEREO_FORMAT(value.stereo_format),
        FieldType: D3D12_VIDEO_FIELD_TYPE(value.field_type),
        DeinterlaceMode: D3D12_VIDEO_PROCESS_DEINTERLACE_FLAGS(value.deinterlace_mode),
        EnableAlphaBlending: windows::core::BOOL::from(value.enable_alpha_blending),
        LumaKey: luma_key_to_windows(&value.luma_key),
        NumPastFrames: value.num_past_frames,
        NumFutureFrames: value.num_future_frames,
        EnableAutoProcessing: windows::core::BOOL::from(value.enable_auto_processing),
    }
}

pub fn process_input_desc1_to_windows(
    value: &md::VideoProcessInputStreamDesc,
) -> ProcessInputStreamDesc1 {
    ProcessInputStreamDesc1 {
        base: process_input_desc_to_windows(value),
        configuration_lut: lut_configuration_to_windows(&value.configuration_lut),
    }
}

pub fn process_output_desc_from_windows(
    value: &D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
) -> md::VideoProcessOutputStreamDesc {
    md::VideoProcessOutputStreamDesc {
        format: value.Format.0 as u32,
        color_space: value.ColorSpace.0,
        alpha_fill_mode: value.AlphaFillMode.0,
        alpha_fill_mode_source_stream_index: value.AlphaFillModeSourceStreamIndex,
        background_color: value.BackgroundColor,
        frame_rate: rational_from_windows(value.FrameRate),
        enable_stereo: value.EnableStereo.as_bool(),
    }
}

pub fn process_output_desc_to_windows(
    value: &md::VideoProcessOutputStreamDesc,
) -> D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC {
    D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC {
        Format: DXGI_FORMAT(value.format as i32),
        ColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
            value.color_space,
        ),
        AlphaFillMode: D3D12_VIDEO_PROCESS_ALPHA_FILL_MODE(value.alpha_fill_mode),
        AlphaFillModeSourceStreamIndex: value.alpha_fill_mode_source_stream_index,
        BackgroundColor: value.background_color,
        FrameRate: rational_to_windows(value.frame_rate),
        EnableStereo: windows::core::BOOL::from(value.enable_stereo),
    }
}

pub fn rect_from_windows(value: RECT) -> md::Rect {
    md::Rect {
        left: value.left,
        top: value.top,
        right: value.right,
        bottom: value.bottom,
    }
}

pub fn rect_to_windows(value: md::Rect) -> RECT {
    RECT {
        left: value.left,
        top: value.top,
        right: value.right,
        bottom: value.bottom,
    }
}

pub fn transform_from_windows(value: &D3D12_VIDEO_PROCESS_TRANSFORM) -> md::VideoProcessTransform {
    md::VideoProcessTransform {
        source_rectangle: rect_from_windows(value.SourceRectangle),
        destination_rectangle: rect_from_windows(value.DestinationRectangle),
        orientation: value.Orientation.0,
    }
}

pub fn transform_to_windows(value: &md::VideoProcessTransform) -> D3D12_VIDEO_PROCESS_TRANSFORM {
    D3D12_VIDEO_PROCESS_TRANSFORM {
        SourceRectangle: rect_to_windows(value.source_rectangle),
        DestinationRectangle: rect_to_windows(value.destination_rectangle),
        Orientation: D3D12_VIDEO_PROCESS_ORIENTATION(value.orientation),
    }
}

pub fn input_rate_from_windows(
    value: &D3D12_VIDEO_PROCESS_INPUT_STREAM_RATE,
) -> md::VideoProcessInputRate {
    md::VideoProcessInputRate {
        output_index: value.OutputIndex,
        input_frame_or_field: value.InputFrameOrField,
    }
}

pub fn input_rate_to_windows(
    value: &md::VideoProcessInputRate,
) -> D3D12_VIDEO_PROCESS_INPUT_STREAM_RATE {
    D3D12_VIDEO_PROCESS_INPUT_STREAM_RATE {
        OutputIndex: value.output_index,
        InputFrameOrField: value.input_frame_or_field,
    }
}

pub fn alpha_blending_from_windows(
    value: &D3D12_VIDEO_PROCESS_ALPHA_BLENDING,
) -> md::VideoProcessAlphaBlending {
    md::VideoProcessAlphaBlending {
        enable: value.Enable.as_bool(),
        alpha: value.Alpha,
    }
}

pub fn alpha_blending_to_windows(
    value: &md::VideoProcessAlphaBlending,
) -> D3D12_VIDEO_PROCESS_ALPHA_BLENDING {
    D3D12_VIDEO_PROCESS_ALPHA_BLENDING {
        Enable: windows::core::BOOL::from(value.enable),
        Alpha: value.alpha,
    }
}

pub fn flags_to_i32(value: D3D12_VIDEO_PROCESS_INPUT_STREAM_FLAGS) -> u32 {
    value.0 as u32
}

pub fn flags_from_u32(value: u32) -> D3D12_VIDEO_PROCESS_INPUT_STREAM_FLAGS {
    D3D12_VIDEO_PROCESS_INPUT_STREAM_FLAGS(value as i32)
}

pub fn command_list_type_for_kind(kind: i32) -> Option<VideoListKind> {
    match D3D12_COMMAND_LIST_TYPE(kind) {
        windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_VIDEO_DECODE => {
            Some(VideoListKind::Decode)
        }
        windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_VIDEO_PROCESS => {
            Some(VideoListKind::Process)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoListKind {
    Decode,
    Process,
}

pub unsafe fn slot_function(raw: *mut c_void, slot: usize) -> usize {
    let table = unsafe { *(raw as *const *const usize) };
    unsafe { *table.add(slot) }
}
