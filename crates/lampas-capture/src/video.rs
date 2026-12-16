use std::ffi::c_void;
use std::mem::{offset_of, size_of};

use ash::vk::{self, Handle};
use lampas_core::ObjectId;
use lampas_core::ObjectKind;
use lampas_model::vulkan::video::*;
use lampas_model::vulkan::{
    StdBlob, StdPointer, VideoBeginCoding, VideoCodingControl, VideoDownsampledPictures,
    VideoDpbSlot, VideoEncode, VideoEncodeRateControl, VideoGopRemaining, VideoInlineQuery,
    VideoInlineSessionParameters, VideoPictureResource, VideoProfile, VideoProfileUsage,
    VideoQuantizationMap, VideoRateControl, VideoRateControlLayer, VideoRateControlLayerBounds,
    VideoRateControlLayerCodec, VideoRateControlState, VideoReferenceSlot, VideoSession,
    VideoSessionParameters, VideoSessionParametersUpdate, VideoStdHeader,
};

use crate::state;

const ST_VIDEO_DECODE_USAGE: i32 = 1_000_024_002;
const ST_VIDEO_ENCODE_RATE_CONTROL: i32 = 1_000_299_001;
const ST_VIDEO_ENCODE_USAGE: i32 = 1_000_299_004;
const ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO: i32 = 1_000_299_008;
pub(crate) const ST_QUERY_POOL_VIDEO_ENCODE_FEEDBACK_CREATE_INFO: i32 = 1_000_299_005;
pub(crate) const ST_QUERY_POOL_VIDEO_ENCODE_PER_PARTITION_FEEDBACK_CREATE_INFO: i32 = 1_000_598_002;
pub(crate) const ST_VIDEO_PROFILE_INFO: i32 = 1_000_023_000;
pub(crate) const ST_VIDEO_PROFILE_LIST_INFO: i32 = 1_000_023_013;
const PROFILE_EXTENSION_TYPES: [i32; 10] = [
    ST_VIDEO_DECODE_H264_PROFILE_INFO,
    ST_VIDEO_DECODE_H265_PROFILE_INFO,
    ST_VIDEO_DECODE_AV1_PROFILE_INFO,
    ST_VIDEO_DECODE_VP9_PROFILE_INFO_KHR,
    ST_VIDEO_ENCODE_H264_PROFILE_INFO,
    ST_VIDEO_ENCODE_H265_PROFILE_INFO,
    STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PROFILE_INFO_KHR,
    ST_VIDEO_DECODE_USAGE,
    ST_VIDEO_ENCODE_USAGE,
    ST_VIDEO_ENCODE_PROFILE_RGB_CONVERSION,
];
const ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_CREATE: i32 = 1_000_038_001;
const ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_ADD: i32 = 1_000_038_002;
const ST_VIDEO_ENCODE_H264_PICTURE_INFO: i32 = 1_000_038_003;
const ST_VIDEO_ENCODE_H264_DPB_SLOT_INFO: i32 = 1_000_038_004;
const ST_VIDEO_ENCODE_H264_GOP_REMAINING: i32 = 1_000_038_006;
const ST_VIDEO_ENCODE_H264_PROFILE_INFO: i32 = 1_000_038_007;
const ST_VIDEO_ENCODE_H264_RATE_CONTROL_INFO: i32 = 1_000_038_008;
const ST_VIDEO_ENCODE_H264_RATE_CONTROL_LAYER_INFO: i32 = 1_000_038_009;
const ST_VIDEO_ENCODE_H264_SESSION_CREATE: i32 = 1_000_038_010;
const ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_CREATE: i32 = 1_000_039_001;
const ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_ADD: i32 = 1_000_039_002;
const ST_VIDEO_ENCODE_H265_PICTURE_INFO: i32 = 1_000_039_003;
const ST_VIDEO_ENCODE_H265_DPB_SLOT_INFO: i32 = 1_000_039_004;
const ST_VIDEO_ENCODE_H265_GOP_REMAINING: i32 = 1_000_039_006;
const ST_VIDEO_ENCODE_H265_PROFILE_INFO: i32 = 1_000_039_007;
const ST_VIDEO_ENCODE_H265_RATE_CONTROL_INFO: i32 = 1_000_039_009;
const ST_VIDEO_ENCODE_H265_RATE_CONTROL_LAYER_INFO: i32 = 1_000_039_010;
const ST_VIDEO_ENCODE_H265_SESSION_CREATE: i32 = 1_000_039_011;
const ST_VIDEO_DECODE_H264_PICTURE_INFO: i32 = 1_000_040_001;
const ST_VIDEO_DECODE_H264_PROFILE_INFO: i32 = 1_000_040_003;
const ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_CREATE: i32 = 1_000_040_004;
const ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_ADD: i32 = 1_000_040_005;
const ST_VIDEO_DECODE_H264_DPB_SLOT_INFO: i32 = 1_000_040_006;
const ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_CREATE: i32 = 1_000_187_001;
const ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_ADD: i32 = 1_000_187_002;
const ST_VIDEO_DECODE_H265_PROFILE_INFO: i32 = 1_000_187_003;
const ST_VIDEO_DECODE_H265_PICTURE_INFO: i32 = 1_000_187_004;
const ST_VIDEO_DECODE_H265_DPB_SLOT_INFO: i32 = 1_000_187_005;
const ST_VIDEO_DECODE_AV1_PICTURE_INFO: i32 = 1_000_512_001;
const ST_VIDEO_DECODE_AV1_PROFILE_INFO: i32 = 1_000_512_003;
const ST_VIDEO_DECODE_AV1_SESSION_PARAMETERS_CREATE: i32 = 1_000_512_004;
const ST_VIDEO_DECODE_AV1_DPB_SLOT_INFO: i32 = 1_000_512_005;
const ST_VIDEO_DECODE_VP9_PROFILE_INFO_KHR: i32 = 1_000_514_003;
const ST_VIDEO_INLINE_QUERY_INFO: i32 = 1_000_515_001;
const ST_VIDEO_ENCODE_SESSION_INTRA_REFRESH_CREATE: i32 = 1_000_552_001;
const ST_VIDEO_ENCODE_QUANTIZATION_MAP_SESSION_PARAMETERS_CREATE: i32 = 1_000_553_005;
const ST_VIDEO_ENCODE_PROFILE_RGB_CONVERSION: i32 = 1_000_390_002;
const ST_VIDEO_ENCODE_SESSION_RGB_CONVERSION_CREATE: i32 = 1_000_390_003;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct QueryPoolVideoEncodePerPartitionFeedbackCreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub max_per_partition_feedback_entries: u32,
    pub per_partition_encode_feedback_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoDecodeVp9ProfileInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub std_profile: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoDecodeVp9PictureInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_std_picture_info: *const StdVideoDecodeVp9PictureInfo,
    pub reference_name_slot_indices: [i32; MAX_VIDEO_VP9_REFERENCES],
    pub uncompressed_header_offset: u32,
    pub compressed_header_offset: u32,
    pub tiles_offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1ProfileInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub std_profile: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1SessionCreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub use_max_level: u32,
    pub max_level: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1SessionParametersCreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_std_sequence_header: *const vk::native::StdVideoAV1SequenceHeader,
    pub p_std_decoder_model_info: *const StdVideoEncodeAv1DecoderModelInfo,
    pub std_operating_point_count: u32,
    pub p_std_operating_points: *const StdVideoEncodeAv1OperatingPointInfo,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1PictureInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub prediction_mode: i32,
    pub rate_control_group: i32,
    pub constant_q_index: u32,
    pub p_std_picture_info: *const StdVideoEncodeAv1PictureInfo,
    pub reference_name_slot_indices: [i32; MAX_VIDEO_AV1_REFERENCES],
    pub primary_reference_cdf_only: u32,
    pub generate_obu_extension_header: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1DpbSlotInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_std_reference_info: *const StdVideoEncodeAv1ReferenceInfo,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1RateControlInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub gop_frame_count: u32,
    pub key_frame_period: u32,
    pub consecutive_bipredictive_frame_count: u32,
    pub temporal_layer_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1QIndexKhr {
    pub intra_q_index: u32,
    pub predictive_q_index: u32,
    pub bipredictive_q_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1FrameSizeKhr {
    pub intra_frame_size: u32,
    pub predictive_frame_size: u32,
    pub bipredictive_frame_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1RateControlLayerInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub use_min_q_index: u32,
    pub min_q_index: VideoEncodeAv1QIndexKhr,
    pub use_max_q_index: u32,
    pub max_q_index: VideoEncodeAv1QIndexKhr,
    pub use_max_frame_size: u32,
    pub max_frame_size: VideoEncodeAv1FrameSizeKhr,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeAv1GopRemainingFrameInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub use_gop_remaining_frames: u32,
    pub gop_remaining_intra: u32,
    pub gop_remaining_predictive: u32,
    pub gop_remaining_bipredictive: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeDownsampledPicturesSessionCreateInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub downsample_factors: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeDownsampledPicturesInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub downsample_factors: u32,
    pub downsampled_input_picture_count: u32,
    pub p_downsampled_input_pictures: *const vk::VideoPictureResourceInfoKHR<'static>,
    pub filter_class: i32,
    pub reference_source: u32,
    pub components: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoDecodeH264InlineSessionParametersInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_std_sps: *const vk::native::StdVideoH264SequenceParameterSet,
    pub p_std_pps: *const vk::native::StdVideoH264PictureParameterSet,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoDecodeH265InlineSessionParametersInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_std_vps: *const vk::native::StdVideoH265VideoParameterSet,
    pub p_std_sps: *const vk::native::StdVideoH265SequenceParameterSet,
    pub p_std_pps: *const vk::native::StdVideoH265PictureParameterSet,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoDecodeAv1InlineSessionParametersInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_std_sequence_header: *const vk::native::StdVideoAV1SequenceHeader,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeSessionIntraRefreshCreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub intra_refresh_mode: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeIntraRefreshInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub intra_refresh_cycle_duration: u32,
    pub intra_refresh_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoReferenceIntraRefreshInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub dirty_intra_refresh_regions: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeQuantizationMapInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub quantization_map: vk::ImageView,
    pub quantization_map_extent: vk::Extent2D,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeQuantizationMapSessionParametersCreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub quantization_map_texel_size: vk::Extent2D,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeRateLimitedQuantizationMapInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub rate_limited: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeProfileRgbConversionInfoValve {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub perform_encode_rgb_conversion: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoEncodeSessionRgbConversionCreateInfoValve {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub rgb_model: u32,
    pub rgb_range: u32,
    pub x_chroma_offset: u32,
    pub y_chroma_offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoVp9ColorConfig {
    pub flags: u32,
    pub bit_depth: u8,
    pub subsampling_x: u8,
    pub subsampling_y: u8,
    pub reserved1: u8,
    pub color_space: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoVp9LoopFilter {
    pub flags: u32,
    pub loop_filter_level: u8,
    pub loop_filter_sharpness: u8,
    pub update_ref_delta: u8,
    pub loop_filter_ref_deltas: [i8; 8],
    pub update_mode_delta: u8,
    pub loop_filter_mode_deltas: [i8; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoVp9Segmentation {
    pub flags: u32,
    pub segmentation_tree_probs: [u8; 7],
    pub segmentation_pred_prob: [u8; 3],
    pub feature_enabled: [u8; 8],
    pub feature_data: [[i16; 4]; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoDecodeVp9PictureInfo {
    pub flags: u32,
    pub profile: i32,
    pub frame_type: i32,
    pub frame_context_idx: u8,
    pub reset_frame_context: u8,
    pub refresh_frame_flags: u8,
    pub ref_frame_sign_bias_mask: u8,
    pub interpolation_filter: i32,
    pub base_q_idx: u8,
    pub delta_q_y_dc: i8,
    pub delta_q_uv_dc: i8,
    pub delta_q_uv_ac: i8,
    pub tile_cols_log2: u8,
    pub tile_rows_log2: u8,
    pub reserved1: [u16; 3],
    pub p_color_config: *const StdVideoVp9ColorConfig,
    pub p_loop_filter: *const StdVideoVp9LoopFilter,
    pub p_segmentation: *const StdVideoVp9Segmentation,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoEncodeAv1DecoderModelInfo {
    pub buffer_delay_length_minus_1: u8,
    pub buffer_removal_time_length_minus_1: u8,
    pub frame_presentation_time_length_minus_1: u8,
    pub reserved1: u8,
    pub num_units_in_decoding_tick: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoEncodeAv1ExtensionHeader {
    pub temporal_id: u8,
    pub spatial_id: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoEncodeAv1OperatingPointInfo {
    pub flags: u32,
    pub operating_point_idc: u16,
    pub seq_level_idx: u8,
    pub seq_tier: u8,
    pub decoder_buffer_delay: u32,
    pub encoder_buffer_delay: u32,
    pub initial_display_delay_minus_1: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoEncodeAv1PictureInfo {
    pub flags: u32,
    pub frame_type: i32,
    pub frame_presentation_time: u32,
    pub current_frame_id: u32,
    pub order_hint: u8,
    pub primary_ref_frame: u8,
    pub refresh_frame_flags: u8,
    pub coded_denom: u8,
    pub render_width_minus_1: u16,
    pub render_height_minus_1: u16,
    pub interpolation_filter: i32,
    pub tx_mode: i32,
    pub delta_q_res: u8,
    pub delta_lf_res: u8,
    pub ref_order_hint: [u8; 8],
    pub ref_frame_idx: [i8; 7],
    pub reserved1: [u8; 3],
    pub delta_frame_id_minus_1: [u32; 7],
    pub p_tile_info: *const vk::native::StdVideoAV1TileInfo,
    pub p_quantization: *const vk::native::StdVideoAV1Quantization,
    pub p_segmentation: *const vk::native::StdVideoAV1Segmentation,
    pub p_loop_filter: *const vk::native::StdVideoAV1LoopFilter,
    pub p_cdef: *const vk::native::StdVideoAV1CDEF,
    pub p_loop_restoration: *const vk::native::StdVideoAV1LoopRestoration,
    pub p_global_motion: *const vk::native::StdVideoAV1GlobalMotion,
    pub p_extension_header: *const StdVideoEncodeAv1ExtensionHeader,
    pub p_buffer_removal_times: *const u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StdVideoEncodeAv1ReferenceInfo {
    pub flags: u32,
    pub ref_frame_id: u32,
    pub frame_type: i32,
    pub order_hint: u8,
    pub reserved1: [u8; 3],
    pub p_extension_header: *const StdVideoEncodeAv1ExtensionHeader,
}

#[repr(C)]
struct ChainHeader {
    s_type: i32,
    p_next: *const c_void,
}

unsafe fn chain_check(p_next: *const c_void, allowed: &[i32], subject: &str) -> bool {
    let mut node = p_next.cast::<ChainHeader>();
    while !node.is_null() {
        let header = unsafe { &*node };
        if !allowed.contains(&header.s_type) {
            state::blocker_now(format!(
                "{subject} carried pNext structure type {}, which lampas does not model",
                header.s_type
            ));
            return false;
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    true
}

unsafe fn chain_find<T>(p_next: *const c_void, s_type: i32) -> Option<*const T> {
    let mut node = p_next.cast::<ChainHeader>();
    while !node.is_null() {
        let header = unsafe { &*node };
        if header.s_type == s_type {
            return Some(node.cast::<T>());
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    None
}

fn plain<T: Copy>(pointer: *const T) -> Option<StdBlob> {
    if pointer.is_null() {
        return None;
    }
    let size = size_of::<T>();
    if size > MAX_STD_BLOB_BYTES {
        state::blocker_now(format!(
            "vk video standard structure of {size} bytes exceeds the capture limit"
        ));
        return None;
    }
    let data = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec() };
    Some(StdBlob {
        stride: u32::try_from(size).ok()?,
        count: 1,
        data,
        pointers: Vec::new(),
    })
}

fn plain_required<T: Copy>(pointer: *const T, subject: &str) -> Option<StdBlob> {
    if pointer.is_null() {
        state::blocker_now(format!("{subject} carried no standard structure pointer"));
        return None;
    }
    plain(pointer)
}

fn plain_array<T: Copy>(pointer: *const T, count: u32, subject: &str) -> Option<StdBlob> {
    if count == 0 {
        return None;
    }
    if pointer.is_null() {
        state::blocker_now(format!(
            "{subject} reported {count} elements but carried no pointer"
        ));
        return None;
    }
    let bytes = usize::try_from(count)
        .ok()
        .and_then(|count| count.checked_mul(size_of::<T>()))
        .filter(|bytes| *bytes <= MAX_STD_BLOB_BYTES);
    let Some(bytes) = bytes else {
        state::blocker_now(format!(
            "{subject} reported {count} elements that exceed the capture limit"
        ));
        return None;
    };
    let data = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), bytes).to_vec() };
    Some(StdBlob {
        stride: u32::try_from(size_of::<T>()).ok()?,
        count,
        data,
        pointers: Vec::new(),
    })
}

fn wire(blob: &mut StdBlob, byte_offset: usize, child: Option<StdBlob>) {
    blob.data[byte_offset..byte_offset + 8].fill(0);
    let Some(child) = child else {
        return;
    };
    blob.pointers.push(StdPointer {
        offset: byte_offset as u32,
        target: Some(Box::new(child)),
    });
}

unsafe fn optional_child<T: Copy>(
    pointer: *const T,
    capture: impl FnOnce(*const T) -> Option<StdBlob>,
) -> Option<StdBlob> {
    if pointer.is_null() {
        None
    } else {
        capture(pointer)
    }
}

unsafe fn h264_scaling_lists(
    pointer: *const vk::native::StdVideoH264ScalingLists,
) -> Option<StdBlob> {
    plain(pointer)
}

unsafe fn h264_hrd_parameters(
    pointer: *const vk::native::StdVideoH264HrdParameters,
) -> Option<StdBlob> {
    plain(pointer)
}

unsafe fn h264_sps_vui(
    pointer: *const vk::native::StdVideoH264SequenceParameterSetVui,
) -> Option<StdBlob> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let mut blob = plain(pointer)?;
    let child = unsafe { optional_child(value.pHrdParameters, |p| h264_hrd_parameters(p)) };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoH264SequenceParameterSetVui,
            pHrdParameters
        ),
        child,
    );
    Some(blob)
}

unsafe fn h264_sps_element(
    blob: &mut StdBlob,
    pointer: *const vk::native::StdVideoH264SequenceParameterSet,
    base: usize,
) -> Option<()> {
    let value = unsafe { &*pointer };
    let offset_count = u32::from(value.num_ref_frames_in_pic_order_cnt_cycle);
    let offset_child = if offset_count > 0 {
        Some(plain_array(
            value.pOffsetForRefFrame,
            offset_count,
            "vk video H.264 sequence parameter set reference frame offsets",
        )?)
    } else {
        None
    };
    wire(
        blob,
        base + offset_of!(
            vk::native::StdVideoH264SequenceParameterSet,
            pOffsetForRefFrame
        ),
        offset_child,
    );
    let scaling = unsafe { optional_child(value.pScalingLists, |p| h264_scaling_lists(p)) };
    wire(
        blob,
        base + offset_of!(vk::native::StdVideoH264SequenceParameterSet, pScalingLists),
        scaling,
    );
    let vui = unsafe { optional_child(value.pSequenceParameterSetVui, |p| h264_sps_vui(p)) };
    wire(
        blob,
        base + offset_of!(
            vk::native::StdVideoH264SequenceParameterSet,
            pSequenceParameterSetVui
        ),
        vui,
    );
    Some(())
}

unsafe fn h264_sps_array(
    pointer: *const vk::native::StdVideoH264SequenceParameterSet,
    count: u32,
) -> Option<StdBlob> {
    let mut blob = plain_array(pointer, count, "vk video H.264 sequence parameter sets")?;
    let stride = size_of::<vk::native::StdVideoH264SequenceParameterSet>();
    for index in 0..count as usize {
        unsafe {
            h264_sps_element(&mut blob, pointer.add(index), index * stride)?;
        }
    }
    Some(blob)
}

unsafe fn h264_pps_element(
    blob: &mut StdBlob,
    pointer: *const vk::native::StdVideoH264PictureParameterSet,
    base: usize,
) -> Option<()> {
    let value = unsafe { &*pointer };
    let scaling = unsafe { optional_child(value.pScalingLists, |p| h264_scaling_lists(p)) };
    wire(
        blob,
        base + offset_of!(vk::native::StdVideoH264PictureParameterSet, pScalingLists),
        scaling,
    );
    Some(())
}

unsafe fn h264_pps_array(
    pointer: *const vk::native::StdVideoH264PictureParameterSet,
    count: u32,
) -> Option<StdBlob> {
    let mut blob = plain_array(pointer, count, "vk video H.264 picture parameter sets")?;
    let stride = size_of::<vk::native::StdVideoH264PictureParameterSet>();
    for index in 0..count as usize {
        unsafe {
            h264_pps_element(&mut blob, pointer.add(index), index * stride)?;
        }
    }
    Some(blob)
}

unsafe fn h264_decode_reference_info(
    pointer: *const vk::native::StdVideoDecodeH264ReferenceInfo,
) -> Option<StdBlob> {
    plain_required(pointer, "StdVideoDecodeH264ReferenceInfo")
}

unsafe fn h264_decode_picture_info(
    pointer: *const vk::native::StdVideoDecodeH264PictureInfo,
) -> Option<StdBlob> {
    plain_required(pointer, "StdVideoDecodeH264PictureInfo")
}

unsafe fn h264_encode_reference_info(
    pointer: *const vk::native::StdVideoEncodeH264ReferenceInfo,
) -> Option<StdBlob> {
    plain_required(pointer, "StdVideoEncodeH264ReferenceInfo")
}

unsafe fn h264_reference_lists(
    pointer: *const vk::native::StdVideoEncodeH264ReferenceListsInfo,
) -> Option<StdBlob> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let mut blob = plain(pointer)?;
    let count0 = u32::from(value.refList0ModOpCount);
    let child0 = if count0 > 0 {
        Some(plain_array(
            value.pRefList0ModOperations,
            count0,
            "vk video H.264 encode reference list 0 modifications",
        )?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoEncodeH264ReferenceListsInfo,
            pRefList0ModOperations
        ),
        child0,
    );
    let count1 = u32::from(value.refList1ModOpCount);
    let child1 = if count1 > 0 {
        Some(plain_array(
            value.pRefList1ModOperations,
            count1,
            "vk video H.264 encode reference list 1 modifications",
        )?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoEncodeH264ReferenceListsInfo,
            pRefList1ModOperations
        ),
        child1,
    );
    let count2 = u32::from(value.refPicMarkingOpCount);
    let child2 = if count2 > 0 {
        Some(plain_array(
            value.pRefPicMarkingOperations,
            count2,
            "vk video H.264 encode reference picture marking operations",
        )?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoEncodeH264ReferenceListsInfo,
            pRefPicMarkingOperations
        ),
        child2,
    );
    Some(blob)
}

unsafe fn h264_encode_picture_info(
    pointer: *const vk::native::StdVideoEncodeH264PictureInfo,
) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoEncodeH264PictureInfo")?;
    let value = unsafe { &*pointer };
    let child = unsafe { optional_child(value.pRefLists, |p| h264_reference_lists(p)) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoEncodeH264PictureInfo, pRefLists),
        child,
    );
    Some(blob)
}

unsafe fn h264_encode_slice_header(
    pointer: *const vk::native::StdVideoEncodeH264SliceHeader,
) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoEncodeH264SliceHeader")?;
    let value = unsafe { &*pointer };
    let child = unsafe { optional_child(value.pWeightTable, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoEncodeH264SliceHeader, pWeightTable),
        child,
    );
    Some(blob)
}

unsafe fn h265_profile_tier_level(
    pointer: *const vk::native::StdVideoH265ProfileTierLevel,
) -> Option<StdBlob> {
    plain(pointer)
}

unsafe fn h265_dec_pic_buf_mgr(
    pointer: *const vk::native::StdVideoH265DecPicBufMgr,
) -> Option<StdBlob> {
    plain(pointer)
}

unsafe fn h265_sub_layer_hrd(
    pointer: *const vk::native::StdVideoH265SubLayerHrdParameters,
    count: u32,
) -> Option<StdBlob> {
    plain_array(pointer, count, "vk video H.265 sub-layer HRD parameters")
}

unsafe fn h265_hrd_parameters(
    pointer: *const vk::native::StdVideoH265HrdParameters,
    sub_layers: u32,
) -> Option<StdBlob> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let mut blob = plain(pointer)?;
    let nal = if sub_layers > 0 && !value.pSubLayerHrdParametersNal.is_null() {
        Some(unsafe { h265_sub_layer_hrd(value.pSubLayerHrdParametersNal, sub_layers) }?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoH265HrdParameters,
            pSubLayerHrdParametersNal
        ),
        nal,
    );
    let vcl = if sub_layers > 0 && !value.pSubLayerHrdParametersVcl.is_null() {
        Some(unsafe { h265_sub_layer_hrd(value.pSubLayerHrdParametersVcl, sub_layers) }?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoH265HrdParameters,
            pSubLayerHrdParametersVcl
        ),
        vcl,
    );
    Some(blob)
}

unsafe fn h265_vps_array(
    pointer: *const vk::native::StdVideoH265VideoParameterSet,
    count: u32,
) -> Option<StdBlob> {
    let mut blob = plain_array(pointer, count, "vk video H.265 video parameter sets")?;
    let stride = size_of::<vk::native::StdVideoH265VideoParameterSet>();
    for index in 0..count as usize {
        let value = unsafe { &*pointer.add(index) };
        let base = index * stride;
        let child = unsafe { optional_child(value.pDecPicBufMgr, |p| h265_dec_pic_buf_mgr(p)) };
        wire(
            &mut blob,
            base + offset_of!(vk::native::StdVideoH265VideoParameterSet, pDecPicBufMgr),
            child,
        );
        let sub_layers = u32::from(value.vps_max_sub_layers_minus1) + 1;
        let child =
            unsafe { optional_child(value.pHrdParameters, |p| h265_hrd_parameters(p, sub_layers)) };
        wire(
            &mut blob,
            base + offset_of!(vk::native::StdVideoH265VideoParameterSet, pHrdParameters),
            child,
        );
        let child =
            unsafe { optional_child(value.pProfileTierLevel, |p| h265_profile_tier_level(p)) };
        wire(
            &mut blob,
            base + offset_of!(vk::native::StdVideoH265VideoParameterSet, pProfileTierLevel),
            child,
        );
    }
    Some(blob)
}

unsafe fn h265_scaling_lists(
    pointer: *const vk::native::StdVideoH265ScalingLists,
) -> Option<StdBlob> {
    plain(pointer)
}

unsafe fn h265_short_term_ref_pic_set(
    pointer: *const vk::native::StdVideoH265ShortTermRefPicSet,
    count: u32,
) -> Option<StdBlob> {
    plain_array(
        pointer,
        count,
        "vk video H.265 short term reference picture sets",
    )
}

unsafe fn h265_predictor_palette_entries(
    pointer: *const vk::native::StdVideoH265PredictorPaletteEntries,
) -> Option<StdBlob> {
    plain(pointer)
}

unsafe fn h265_sps_vui(
    pointer: *const vk::native::StdVideoH265SequenceParameterSetVui,
    sub_layers: u32,
) -> Option<StdBlob> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let mut blob = plain(pointer)?;
    let child =
        unsafe { optional_child(value.pHrdParameters, |p| h265_hrd_parameters(p, sub_layers)) };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoH265SequenceParameterSetVui,
            pHrdParameters
        ),
        child,
    );
    Some(blob)
}

unsafe fn h265_sps_array(
    pointer: *const vk::native::StdVideoH265SequenceParameterSet,
    count: u32,
) -> Option<StdBlob> {
    let mut blob = plain_array(pointer, count, "vk video H.265 sequence parameter sets")?;
    let stride = size_of::<vk::native::StdVideoH265SequenceParameterSet>();
    for index in 0..count as usize {
        let value = unsafe { &*pointer.add(index) };
        let base = index * stride;
        let child =
            unsafe { optional_child(value.pProfileTierLevel, |p| h265_profile_tier_level(p)) };
        wire(
            &mut blob,
            base + offset_of!(
                vk::native::StdVideoH265SequenceParameterSet,
                pProfileTierLevel
            ),
            child,
        );
        let child = unsafe { optional_child(value.pDecPicBufMgr, |p| h265_dec_pic_buf_mgr(p)) };
        wire(
            &mut blob,
            base + offset_of!(vk::native::StdVideoH265SequenceParameterSet, pDecPicBufMgr),
            child,
        );
        let child = unsafe { optional_child(value.pScalingLists, |p| h265_scaling_lists(p)) };
        wire(
            &mut blob,
            base + offset_of!(vk::native::StdVideoH265SequenceParameterSet, pScalingLists),
            child,
        );
        let short_term_count = u32::from(value.num_short_term_ref_pic_sets);
        let short_term = if short_term_count > 0 {
            Some(unsafe {
                h265_short_term_ref_pic_set(value.pShortTermRefPicSet, short_term_count)
            }?)
        } else {
            None
        };
        wire(
            &mut blob,
            base + offset_of!(
                vk::native::StdVideoH265SequenceParameterSet,
                pShortTermRefPicSet
            ),
            short_term,
        );
        let long_term = unsafe { optional_child(value.pLongTermRefPicsSps, plain) };
        wire(
            &mut blob,
            base + offset_of!(
                vk::native::StdVideoH265SequenceParameterSet,
                pLongTermRefPicsSps
            ),
            long_term,
        );
        let sub_layers = u32::from(value.sps_max_sub_layers_minus1) + 1;
        let child = unsafe {
            optional_child(value.pSequenceParameterSetVui, |p| {
                h265_sps_vui(p, sub_layers)
            })
        };
        wire(
            &mut blob,
            base + offset_of!(
                vk::native::StdVideoH265SequenceParameterSet,
                pSequenceParameterSetVui
            ),
            child,
        );
        let child = unsafe {
            optional_child(value.pPredictorPaletteEntries, |p| {
                h265_predictor_palette_entries(p)
            })
        };
        wire(
            &mut blob,
            base + offset_of!(
                vk::native::StdVideoH265SequenceParameterSet,
                pPredictorPaletteEntries
            ),
            child,
        );
    }
    Some(blob)
}

unsafe fn h265_pps_array(
    pointer: *const vk::native::StdVideoH265PictureParameterSet,
    count: u32,
) -> Option<StdBlob> {
    let mut blob = plain_array(pointer, count, "vk video H.265 picture parameter sets")?;
    let stride = size_of::<vk::native::StdVideoH265PictureParameterSet>();
    for index in 0..count as usize {
        let value = unsafe { &*pointer.add(index) };
        let base = index * stride;
        let child = unsafe { optional_child(value.pScalingLists, |p| h265_scaling_lists(p)) };
        wire(
            &mut blob,
            base + offset_of!(vk::native::StdVideoH265PictureParameterSet, pScalingLists),
            child,
        );
        let child = unsafe {
            optional_child(value.pPredictorPaletteEntries, |p| {
                h265_predictor_palette_entries(p)
            })
        };
        wire(
            &mut blob,
            base + offset_of!(
                vk::native::StdVideoH265PictureParameterSet,
                pPredictorPaletteEntries
            ),
            child,
        );
    }
    Some(blob)
}

unsafe fn h265_decode_reference_info(
    pointer: *const vk::native::StdVideoDecodeH265ReferenceInfo,
) -> Option<StdBlob> {
    plain_required(pointer, "StdVideoDecodeH265ReferenceInfo")
}

unsafe fn h265_decode_picture_info(
    pointer: *const vk::native::StdVideoDecodeH265PictureInfo,
) -> Option<StdBlob> {
    plain_required(pointer, "StdVideoDecodeH265PictureInfo")
}

unsafe fn h265_encode_reference_info(
    pointer: *const vk::native::StdVideoEncodeH265ReferenceInfo,
) -> Option<StdBlob> {
    plain_required(pointer, "StdVideoEncodeH265ReferenceInfo")
}

unsafe fn h265_encode_picture_info(
    pointer: *const vk::native::StdVideoEncodeH265PictureInfo,
) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoEncodeH265PictureInfo")?;
    let value = unsafe { &*pointer };
    let child = unsafe { optional_child(value.pRefLists, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoEncodeH265PictureInfo, pRefLists),
        child,
    );
    let child = unsafe {
        optional_child(value.pShortTermRefPicSet, |p| {
            h265_short_term_ref_pic_set(p, 1)
        })
    };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoEncodeH265PictureInfo,
            pShortTermRefPicSet
        ),
        child,
    );
    let child = unsafe { optional_child(value.pLongTermRefPics, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoEncodeH265PictureInfo, pLongTermRefPics),
        child,
    );
    Some(blob)
}

unsafe fn h265_encode_slice_header(
    pointer: *const vk::native::StdVideoEncodeH265SliceSegmentHeader,
) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoEncodeH265SliceSegmentHeader")?;
    let value = unsafe { &*pointer };
    let child = unsafe { optional_child(value.pWeightTable, plain) };
    wire(
        &mut blob,
        offset_of!(
            vk::native::StdVideoEncodeH265SliceSegmentHeader,
            pWeightTable
        ),
        child,
    );
    Some(blob)
}

unsafe fn av1_sequence_header(
    pointer: *const vk::native::StdVideoAV1SequenceHeader,
) -> Option<StdBlob> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let mut blob = plain(pointer)?;
    let child = unsafe { optional_child(value.pColorConfig, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoAV1SequenceHeader, pColorConfig),
        child,
    );
    let child = unsafe { optional_child(value.pTimingInfo, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoAV1SequenceHeader, pTimingInfo),
        child,
    );
    Some(blob)
}

unsafe fn av1_tile_info(pointer: *const vk::native::StdVideoAV1TileInfo) -> Option<StdBlob> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let mut blob = plain(pointer)?;
    let cols = u32::from(value.TileCols);
    let rows = u32::from(value.TileRows);
    let col_starts = if !value.pMiColStarts.is_null() && cols > 0 {
        Some(plain_array(
            value.pMiColStarts,
            cols,
            "vk video AV1 tile column starts",
        )?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoAV1TileInfo, pMiColStarts),
        col_starts,
    );
    let row_starts = if !value.pMiRowStarts.is_null() && rows > 0 {
        Some(plain_array(
            value.pMiRowStarts,
            rows,
            "vk video AV1 tile row starts",
        )?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoAV1TileInfo, pMiRowStarts),
        row_starts,
    );
    let widths = if !value.pWidthInSbsMinus1.is_null() && cols > 0 {
        Some(plain_array(
            value.pWidthInSbsMinus1,
            cols,
            "vk video AV1 tile column widths",
        )?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoAV1TileInfo, pWidthInSbsMinus1),
        widths,
    );
    let heights = if !value.pHeightInSbsMinus1.is_null() && rows > 0 {
        Some(plain_array(
            value.pHeightInSbsMinus1,
            rows,
            "vk video AV1 tile row heights",
        )?)
    } else {
        None
    };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoAV1TileInfo, pHeightInSbsMinus1),
        heights,
    );
    Some(blob)
}

unsafe fn av1_decode_picture_info(
    pointer: *const vk::native::StdVideoDecodeAV1PictureInfo,
) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoDecodeAV1PictureInfo")?;
    let value = unsafe { &*pointer };
    let child = unsafe { optional_child(value.pTileInfo, |p| av1_tile_info(p)) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pTileInfo),
        child,
    );
    let child = unsafe { optional_child(value.pQuantization, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pQuantization),
        child,
    );
    let child = unsafe { optional_child(value.pSegmentation, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pSegmentation),
        child,
    );
    let child = unsafe { optional_child(value.pLoopFilter, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pLoopFilter),
        child,
    );
    let child = unsafe { optional_child(value.pCDEF, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pCDEF),
        child,
    );
    let child = unsafe { optional_child(value.pLoopRestoration, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pLoopRestoration),
        child,
    );
    let child = unsafe { optional_child(value.pGlobalMotion, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pGlobalMotion),
        child,
    );
    let child = unsafe { optional_child(value.pFilmGrain, plain) };
    wire(
        &mut blob,
        offset_of!(vk::native::StdVideoDecodeAV1PictureInfo, pFilmGrain),
        child,
    );
    Some(blob)
}

unsafe fn av1_decode_reference_info(
    pointer: *const vk::native::StdVideoDecodeAV1ReferenceInfo,
) -> Option<StdBlob> {
    plain_required(pointer, "StdVideoDecodeAV1ReferenceInfo")
}

unsafe fn av1_encode_extension_header(
    pointer: *const StdVideoEncodeAv1ExtensionHeader,
) -> Option<StdBlob> {
    plain(pointer)
}

unsafe fn av1_encode_reference_info(
    pointer: *const StdVideoEncodeAv1ReferenceInfo,
) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoEncodeAV1ReferenceInfo")?;
    let value = unsafe { &*pointer };
    let child =
        unsafe { optional_child(value.p_extension_header, |p| av1_encode_extension_header(p)) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1ReferenceInfo, p_extension_header),
        child,
    );
    Some(blob)
}

unsafe fn av1_encode_picture_info(pointer: *const StdVideoEncodeAv1PictureInfo) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoEncodeAV1PictureInfo")?;
    let value = unsafe { &*pointer };
    if !value.p_buffer_removal_times.is_null() {
        state::blocker_now(
            "a StdVideoEncodeAV1PictureInfo carried buffer removal times whose operating point count lampas cannot determine from the picture structure"
                .to_owned(),
        );
        return None;
    }
    let child = unsafe { optional_child(value.p_tile_info, |p| av1_tile_info(p)) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_tile_info),
        child,
    );
    let child = unsafe { optional_child(value.p_quantization, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_quantization),
        child,
    );
    let child = unsafe { optional_child(value.p_segmentation, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_segmentation),
        child,
    );
    let child = unsafe { optional_child(value.p_loop_filter, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_loop_filter),
        child,
    );
    let child = unsafe { optional_child(value.p_cdef, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_cdef),
        child,
    );
    let child = unsafe { optional_child(value.p_loop_restoration, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_loop_restoration),
        child,
    );
    let child = unsafe { optional_child(value.p_global_motion, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_global_motion),
        child,
    );
    let child =
        unsafe { optional_child(value.p_extension_header, |p| av1_encode_extension_header(p)) };
    wire(
        &mut blob,
        offset_of!(StdVideoEncodeAv1PictureInfo, p_extension_header),
        child,
    );
    Some(blob)
}

unsafe fn vp9_decode_picture_info(pointer: *const StdVideoDecodeVp9PictureInfo) -> Option<StdBlob> {
    let mut blob = plain_required(pointer, "StdVideoDecodeVP9PictureInfo")?;
    let value = unsafe { &*pointer };
    let child = unsafe { optional_child(value.p_color_config, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoDecodeVp9PictureInfo, p_color_config),
        child,
    );
    let child = unsafe { optional_child(value.p_loop_filter, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoDecodeVp9PictureInfo, p_loop_filter),
        child,
    );
    let child = unsafe { optional_child(value.p_segmentation, plain) };
    wire(
        &mut blob,
        offset_of!(StdVideoDecodeVp9PictureInfo, p_segmentation),
        child,
    );
    Some(blob)
}

fn view_id(image_view: vk::ImageView) -> ObjectId {
    if image_view.is_null() {
        state::blocker_now("vk video referenced a null image view binding".to_owned());
        ObjectId::NONE
    } else {
        state::object_id_of(ObjectKind::ImageView, image_view.as_raw() as usize)
    }
}

fn session_id(session: vk::VideoSessionKHR) -> ObjectId {
    if session.is_null() {
        ObjectId::NONE
    } else {
        state::object_id_of(ObjectKind::VideoSession, session.as_raw() as usize)
    }
}

pub fn session_parameters_id(parameters: vk::VideoSessionParametersKHR) -> ObjectId {
    if parameters.is_null() {
        ObjectId::NONE
    } else {
        state::object_id_of(
            ObjectKind::VideoSessionParameters,
            parameters.as_raw() as usize,
        )
    }
}

unsafe fn capture_profile(
    pointer: *const vk::VideoProfileInfoKHR<'_>,
    chain: *const c_void,
    extra_allowed: &[i32],
) -> Option<VideoProfile> {
    if pointer.is_null() {
        state::blocker_now("vk video profile carried no VkVideoProfileInfoKHR pointer".to_owned());
        return None;
    }
    let value = unsafe { &*pointer };
    let mut allowed = PROFILE_EXTENSION_TYPES.to_vec();
    allowed.extend_from_slice(extra_allowed);
    if !unsafe { chain_check(chain, &allowed, "VkVideoProfileInfoKHR") } {
        return None;
    }
    let codec = if let Some(profile) = unsafe {
        chain_find::<vk::VideoDecodeH264ProfileInfoKHR>(chain, ST_VIDEO_DECODE_H264_PROFILE_INFO)
    } {
        let profile = unsafe { &*profile };
        VideoCodecProfile::DecodeH264 {
            profile_idc: profile.std_profile_idc,
            picture_layout: profile.picture_layout.as_raw(),
        }
    } else if let Some(profile) = unsafe {
        chain_find::<vk::VideoDecodeH265ProfileInfoKHR>(chain, ST_VIDEO_DECODE_H265_PROFILE_INFO)
    } {
        let profile = unsafe { &*profile };
        VideoCodecProfile::DecodeH265 {
            profile_idc: profile.std_profile_idc,
        }
    } else if let Some(profile) = unsafe {
        chain_find::<vk::VideoDecodeAV1ProfileInfoKHR>(chain, ST_VIDEO_DECODE_AV1_PROFILE_INFO)
    } {
        let profile = unsafe { &*profile };
        VideoCodecProfile::DecodeAv1 {
            profile: profile.std_profile,
            film_grain_support: profile.film_grain_support != 0,
        }
    } else if let Some(profile) = unsafe {
        chain_find::<VideoDecodeVp9ProfileInfoKhr>(chain, ST_VIDEO_DECODE_VP9_PROFILE_INFO_KHR)
    } {
        let profile = unsafe { &*profile };
        VideoCodecProfile::DecodeVp9 {
            profile: profile.std_profile as u32,
        }
    } else if let Some(profile) = unsafe {
        chain_find::<vk::VideoEncodeH264ProfileInfoKHR>(chain, ST_VIDEO_ENCODE_H264_PROFILE_INFO)
    } {
        let profile = unsafe { &*profile };
        VideoCodecProfile::EncodeH264 {
            profile_idc: profile.std_profile_idc,
        }
    } else if let Some(profile) = unsafe {
        chain_find::<vk::VideoEncodeH265ProfileInfoKHR>(chain, ST_VIDEO_ENCODE_H265_PROFILE_INFO)
    } {
        let profile = unsafe { &*profile };
        VideoCodecProfile::EncodeH265 {
            profile_idc: profile.std_profile_idc,
        }
    } else if let Some(profile) = unsafe {
        chain_find::<VideoEncodeAv1ProfileInfoKhr>(
            chain,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PROFILE_INFO_KHR,
        )
    } {
        let profile = unsafe { &*profile };
        VideoCodecProfile::EncodeAv1 {
            profile: profile.std_profile as u32,
        }
    } else {
        state::blocker_now(format!(
            "VkVideoProfileInfoKHR carried codec operation {:#x} without a codec profile lampas models, so the capture is marked unsupported",
            value.video_codec_operation.as_raw()
        ));
        return None;
    };
    let usage = if let Some(usage) =
        unsafe { chain_find::<vk::VideoDecodeUsageInfoKHR>(chain, ST_VIDEO_DECODE_USAGE) }
    {
        let usage = unsafe { &*usage };
        Some(VideoProfileUsage::Decode {
            usage_hints: usage.video_usage_hints.as_raw(),
        })
    } else if let Some(usage) =
        unsafe { chain_find::<vk::VideoEncodeUsageInfoKHR>(chain, ST_VIDEO_ENCODE_USAGE) }
    {
        let usage = unsafe { &*usage };
        Some(VideoProfileUsage::Encode {
            usage_hints: usage.video_usage_hints.as_raw(),
            content_hints: usage.video_content_hints.as_raw(),
            tuning_mode: usage.tuning_mode.as_raw() as u32,
        })
    } else {
        None
    };
    let rgb_conversion = unsafe {
        chain_find::<VideoEncodeProfileRgbConversionInfoValve>(
            chain,
            ST_VIDEO_ENCODE_PROFILE_RGB_CONVERSION,
        )
    }
    .map(|info| unsafe { (*info).perform_encode_rgb_conversion != 0 });
    Some(VideoProfile {
        codec_operation: value.video_codec_operation.as_raw(),
        chroma_subsampling: value.chroma_subsampling.as_raw(),
        luma_bit_depth: value.luma_bit_depth.as_raw(),
        chroma_bit_depth: value.chroma_bit_depth.as_raw(),
        codec,
        usage,
        rgb_conversion,
    })
}

pub(crate) unsafe fn capture_video_profile_list(
    p_next: *const c_void,
) -> Option<Vec<VideoProfile>> {
    let Some(pointer) = (unsafe {
        chain_find::<vk::VideoProfileListInfoKHR<'static>>(p_next, ST_VIDEO_PROFILE_LIST_INFO)
    }) else {
        return Some(Vec::new());
    };
    if pointer.is_null() {
        state::blocker_now(
            "a video profile list extension carried no VkVideoProfileListInfoKHR pointer"
                .to_owned(),
        );
        return None;
    }
    let list = unsafe { &*pointer };
    if list.profile_count == 0 {
        return Some(Vec::new());
    }
    if list.p_profiles.is_null() {
        state::blocker_now(
            "VkVideoProfileListInfoKHR declared profiles without a profile pointer".to_owned(),
        );
        return None;
    }
    let profiles =
        unsafe { std::slice::from_raw_parts(list.p_profiles, list.profile_count as usize) };
    let mut output = Vec::with_capacity(profiles.len());
    for profile in profiles {
        output.push(unsafe { capture_profile(profile as *const _, profile.p_next, &[]) }?);
    }
    Some(output)
}

pub struct CapturedVideoEncodeFeedbackQueryPool {
    pub profile: VideoProfile,
    pub encode_feedback_flags: u32,
    pub per_partition_feedback: Option<(u32, u32)>,
}

pub unsafe fn capture_video_encode_feedback_query_pool(
    info: &vk::QueryPoolCreateInfo<'_>,
) -> Option<CapturedVideoEncodeFeedbackQueryPool> {
    let mut allowed = PROFILE_EXTENSION_TYPES.to_vec();
    allowed.push(ST_VIDEO_PROFILE_INFO);
    allowed.push(ST_QUERY_POOL_VIDEO_ENCODE_FEEDBACK_CREATE_INFO);
    allowed.push(ST_QUERY_POOL_VIDEO_ENCODE_PER_PARTITION_FEEDBACK_CREATE_INFO);
    if !unsafe { chain_check(info.p_next, &allowed, "VkQueryPoolCreateInfo") } {
        return None;
    }
    let Some(profile_pointer) =
        (unsafe { chain_find::<vk::VideoProfileInfoKHR>(info.p_next, ST_VIDEO_PROFILE_INFO) })
    else {
        state::blocker_now(
            "vk video encode feedback query pool carried no VkVideoProfileInfoKHR".to_owned(),
        );
        return None;
    };
    let profile = unsafe {
        capture_profile(
            profile_pointer,
            info.p_next,
            &[
                ST_VIDEO_PROFILE_INFO,
                ST_QUERY_POOL_VIDEO_ENCODE_FEEDBACK_CREATE_INFO,
                ST_QUERY_POOL_VIDEO_ENCODE_PER_PARTITION_FEEDBACK_CREATE_INFO,
            ],
        )
    }?;
    let Some(feedback_pointer) = (unsafe {
        chain_find::<vk::QueryPoolVideoEncodeFeedbackCreateInfoKHR>(
            info.p_next,
            ST_QUERY_POOL_VIDEO_ENCODE_FEEDBACK_CREATE_INFO,
        )
    }) else {
        state::blocker_now(
            "vk video encode feedback query pool carried no encode feedback create info".to_owned(),
        );
        return None;
    };
    let feedback = unsafe { &*feedback_pointer };
    let per_partition = unsafe {
        chain_find::<QueryPoolVideoEncodePerPartitionFeedbackCreateInfoKhr>(
            info.p_next,
            ST_QUERY_POOL_VIDEO_ENCODE_PER_PARTITION_FEEDBACK_CREATE_INFO,
        )
    }
    .map(|pointer| unsafe {
        (
            (*pointer).max_per_partition_feedback_entries,
            (*pointer).per_partition_encode_feedback_flags,
        )
    });
    Some(CapturedVideoEncodeFeedbackQueryPool {
        profile,
        encode_feedback_flags: feedback.encode_feedback_flags.as_raw(),
        per_partition_feedback: per_partition,
    })
}

pub unsafe fn capture_session(info: &vk::VideoSessionCreateInfoKHR<'_>) -> Option<VideoSession> {
    let allowed = [
        ST_VIDEO_ENCODE_H264_SESSION_CREATE,
        ST_VIDEO_ENCODE_H265_SESSION_CREATE,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_CREATE_INFO_KHR,
        ST_VIDEO_ENCODE_SESSION_INTRA_REFRESH_CREATE,
        ST_VIDEO_ENCODE_SESSION_RGB_CONVERSION_CREATE,
        STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_SESSION_CREATE_INFO_NV,
    ];
    if !unsafe { chain_check(info.p_next, &allowed, "VkVideoSessionCreateInfoKHR") } {
        return None;
    }
    let profile_chain = if info.p_video_profile.is_null() {
        std::ptr::null()
    } else {
        unsafe { (*info.p_video_profile).p_next }
    };
    let profile = unsafe { capture_profile(info.p_video_profile, profile_chain, &[]) }?;
    let std_header = if info.p_std_header_version.is_null() {
        None
    } else {
        let version = unsafe { &*info.p_std_header_version };
        let bytes: Vec<u8> = version
            .extension_name
            .iter()
            .take_while(|byte| **byte != 0)
            .map(|byte| *byte as u8)
            .collect();
        let name = String::from_utf8(bytes).unwrap_or_else(|error| {
            state::blocker_now(
                "vk video session create info carried a non UTF-8 standard header extension name"
                    .to_owned(),
            );
            String::from_utf8_lossy(error.as_bytes()).into_owned()
        });
        Some(VideoStdHeader {
            name,
            spec_version: version.spec_version,
        })
    };
    let encode_h264 = unsafe {
        chain_find::<vk::VideoEncodeH264SessionCreateInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H264_SESSION_CREATE,
        )
    }
    .map(|level| {
        let level = unsafe { &*level };
        VideoLevel {
            use_max_level: level.use_max_level_idc != 0,
            max_level: level.max_level_idc,
        }
    });
    let encode_h265 = unsafe {
        chain_find::<vk::VideoEncodeH265SessionCreateInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H265_SESSION_CREATE,
        )
    }
    .map(|level| {
        let level = unsafe { &*level };
        VideoLevel {
            use_max_level: level.use_max_level_idc != 0,
            max_level: level.max_level_idc,
        }
    });
    let encode_av1 = unsafe {
        chain_find::<VideoEncodeAv1SessionCreateInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_CREATE_INFO_KHR,
        )
    }
    .map(|level| {
        let level = unsafe { &*level };
        VideoLevel {
            use_max_level: level.use_max_level != 0,
            max_level: level.max_level as u32,
        }
    });
    let intra_refresh_mode = unsafe {
        chain_find::<VideoEncodeSessionIntraRefreshCreateInfoKhr>(
            info.p_next,
            ST_VIDEO_ENCODE_SESSION_INTRA_REFRESH_CREATE,
        )
    }
    .map(|info| unsafe { (*info).intra_refresh_mode as u32 });
    let rgb_conversion = unsafe {
        chain_find::<VideoEncodeSessionRgbConversionCreateInfoValve>(
            info.p_next,
            ST_VIDEO_ENCODE_SESSION_RGB_CONVERSION_CREATE,
        )
    }
    .map(|info| {
        let info = unsafe { &*info };
        VideoRgbConversion {
            model: info.rgb_model,
            range: info.rgb_range,
            x_chroma_offset: info.x_chroma_offset,
            y_chroma_offset: info.y_chroma_offset,
        }
    });
    let downsample_factors = unsafe {
        chain_find::<VideoEncodeDownsampledPicturesSessionCreateInfoNv>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_SESSION_CREATE_INFO_NV,
        )
    }
    .map(|info| unsafe { (*info).downsample_factors });
    Some(VideoSession {
        queue_family_index: info.queue_family_index,
        flags: info.flags.as_raw(),
        profile,
        picture_format: info.picture_format.as_raw() as u32,
        max_coded_extent: [info.max_coded_extent.width, info.max_coded_extent.height],
        reference_picture_format: info.reference_picture_format.as_raw() as u32,
        max_dpb_slots: info.max_dpb_slots,
        max_active_reference_pictures: info.max_active_reference_pictures,
        std_header,
        encode_h264,
        encode_h265,
        encode_av1,
        intra_refresh_mode,
        rgb_conversion,
        downsample_factors,
    })
}

unsafe fn capture_h264_add(
    pointer: *const vk::VideoDecodeH264SessionParametersAddInfoKHR<'_>,
) -> Option<VideoH264ParametersAdd> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let sps = unsafe { h264_sps_array(value.p_std_sp_ss, value.std_sps_count) };
    if value.std_sps_count > 0 && sps.is_none() {
        return None;
    }
    let pps = unsafe { h264_pps_array(value.p_std_pp_ss, value.std_pps_count) };
    if value.std_pps_count > 0 && pps.is_none() {
        return None;
    }
    Some(VideoH264ParametersAdd { sps, pps })
}

unsafe fn capture_h264_encode_add(
    pointer: *const vk::VideoEncodeH264SessionParametersAddInfoKHR<'_>,
) -> Option<VideoH264ParametersAdd> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let sps = unsafe { h264_sps_array(value.p_std_sp_ss, value.std_sps_count) };
    if value.std_sps_count > 0 && sps.is_none() {
        return None;
    }
    let pps = unsafe { h264_pps_array(value.p_std_pp_ss, value.std_pps_count) };
    if value.std_pps_count > 0 && pps.is_none() {
        return None;
    }
    Some(VideoH264ParametersAdd { sps, pps })
}

unsafe fn capture_h265_add(
    pointer: *const vk::VideoDecodeH265SessionParametersAddInfoKHR<'_>,
) -> Option<VideoH265ParametersAdd> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let vps = unsafe { h265_vps_array(value.p_std_vp_ss, value.std_vps_count) };
    if value.std_vps_count > 0 && vps.is_none() {
        return None;
    }
    let sps = unsafe { h265_sps_array(value.p_std_sp_ss, value.std_sps_count) };
    if value.std_sps_count > 0 && sps.is_none() {
        return None;
    }
    let pps = unsafe { h265_pps_array(value.p_std_pp_ss, value.std_pps_count) };
    if value.std_pps_count > 0 && pps.is_none() {
        return None;
    }
    Some(VideoH265ParametersAdd { vps, sps, pps })
}

unsafe fn capture_h265_encode_add(
    pointer: *const vk::VideoEncodeH265SessionParametersAddInfoKHR<'_>,
) -> Option<VideoH265ParametersAdd> {
    if pointer.is_null() {
        return None;
    }
    let value = unsafe { &*pointer };
    let vps = unsafe { h265_vps_array(value.p_std_vp_ss, value.std_vps_count) };
    if value.std_vps_count > 0 && vps.is_none() {
        return None;
    }
    let sps = unsafe { h265_sps_array(value.p_std_sp_ss, value.std_sps_count) };
    if value.std_sps_count > 0 && sps.is_none() {
        return None;
    }
    let pps = unsafe { h265_pps_array(value.p_std_pp_ss, value.std_pps_count) };
    if value.std_pps_count > 0 && pps.is_none() {
        return None;
    }
    Some(VideoH265ParametersAdd { vps, sps, pps })
}

unsafe fn capture_av1_dictionary(
    sequence_header: *const vk::native::StdVideoAV1SequenceHeader,
    decoder_model: *const StdVideoEncodeAv1DecoderModelInfo,
    operating_point_count: u32,
    operating_points: *const StdVideoEncodeAv1OperatingPointInfo,
) -> Option<VideoAv1Dictionary> {
    if sequence_header.is_null() {
        state::blocker_now("vk video AV1 session parameters carried no sequence header".to_owned());
        return None;
    }
    let sequence = Some(unsafe { av1_sequence_header(sequence_header) }?);
    let model = unsafe { optional_child(decoder_model, plain) };
    let points = if operating_point_count == 0 {
        None
    } else {
        let points = plain_array(
            operating_points,
            operating_point_count,
            "vk video AV1 encode operating points",
        )?;
        Some(points)
    };
    Some(VideoAv1Dictionary {
        sequence_header: sequence,
        decoder_model: model,
        operating_points: points,
    })
}

pub unsafe fn capture_session_parameters(
    info: &vk::VideoSessionParametersCreateInfoKHR<'_>,
) -> Option<VideoSessionParameters> {
    let allowed = [
        ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_CREATE,
        ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_CREATE,
        ST_VIDEO_DECODE_AV1_SESSION_PARAMETERS_CREATE,
        ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_CREATE,
        ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_CREATE,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_PARAMETERS_CREATE_INFO_KHR,
        ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO,
        ST_VIDEO_ENCODE_QUANTIZATION_MAP_SESSION_PARAMETERS_CREATE,
    ];
    if !unsafe {
        chain_check(
            info.p_next,
            &allowed,
            "VkVideoSessionParametersCreateInfoKHR",
        )
    } {
        return None;
    }
    let session = session_id(info.video_session);
    if session.is_none() {
        state::blocker_now(
            "vkCreateVideoSessionParametersKHR named a video session whose creation the capture did not record"
                .to_owned(),
        );
        return None;
    }
    let template = if info.video_session_parameters_template.is_null() {
        None
    } else {
        let id = session_parameters_id(info.video_session_parameters_template);
        if id.is_none() {
            state::blocker_now(
                "vkCreateVideoSessionParametersKHR named a template whose creation the capture did not record"
                    .to_owned(),
            );
            return None;
        }
        Some(id)
    };
    unsafe fn h264_create(
        pointer: *const vk::VideoDecodeH264SessionParametersCreateInfoKHR<'_>,
    ) -> Option<VideoH264ParametersCreate> {
        if pointer.is_null() {
            return None;
        }
        let value = unsafe { &*pointer };
        let add = if value.p_parameters_add_info.is_null() {
            VideoH264ParametersAdd::default()
        } else {
            unsafe { capture_h264_add(value.p_parameters_add_info) }?
        };
        Some(VideoH264ParametersCreate {
            max_sps_count: value.max_std_sps_count,
            max_pps_count: value.max_std_pps_count,
            add,
        })
    }
    unsafe fn h264_encode_create(
        pointer: *const vk::VideoEncodeH264SessionParametersCreateInfoKHR<'_>,
    ) -> Option<VideoH264ParametersCreate> {
        if pointer.is_null() {
            return None;
        }
        let value = unsafe { &*pointer };
        let add = if value.p_parameters_add_info.is_null() {
            VideoH264ParametersAdd::default()
        } else {
            unsafe { capture_h264_encode_add(value.p_parameters_add_info) }?
        };
        Some(VideoH264ParametersCreate {
            max_sps_count: value.max_std_sps_count,
            max_pps_count: value.max_std_pps_count,
            add,
        })
    }
    unsafe fn h265_create(
        pointer: *const vk::VideoDecodeH265SessionParametersCreateInfoKHR<'_>,
    ) -> Option<VideoH265ParametersCreate> {
        if pointer.is_null() {
            return None;
        }
        let value = unsafe { &*pointer };
        let add = if value.p_parameters_add_info.is_null() {
            VideoH265ParametersAdd::default()
        } else {
            unsafe { capture_h265_add(value.p_parameters_add_info) }?
        };
        Some(VideoH265ParametersCreate {
            max_vps_count: value.max_std_vps_count,
            max_sps_count: value.max_std_sps_count,
            max_pps_count: value.max_std_pps_count,
            add,
        })
    }
    unsafe fn h265_encode_create(
        pointer: *const vk::VideoEncodeH265SessionParametersCreateInfoKHR<'_>,
    ) -> Option<VideoH265ParametersCreate> {
        if pointer.is_null() {
            return None;
        }
        let value = unsafe { &*pointer };
        let add = if value.p_parameters_add_info.is_null() {
            VideoH265ParametersAdd::default()
        } else {
            unsafe { capture_h265_encode_add(value.p_parameters_add_info) }?
        };
        Some(VideoH265ParametersCreate {
            max_vps_count: value.max_std_vps_count,
            max_sps_count: value.max_std_sps_count,
            max_pps_count: value.max_std_pps_count,
            add,
        })
    }
    let decode_h264 = unsafe {
        chain_find::<vk::VideoDecodeH264SessionParametersCreateInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_CREATE,
        )
    }
    .map(|pointer| unsafe { h264_create(pointer) })
    .transpose_option()?;
    let decode_h265 = unsafe {
        chain_find::<vk::VideoDecodeH265SessionParametersCreateInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_CREATE,
        )
    }
    .map(|pointer| unsafe { h265_create(pointer) })
    .transpose_option()?;
    let decode_av1 = unsafe {
        chain_find::<vk::VideoDecodeAV1SessionParametersCreateInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_AV1_SESSION_PARAMETERS_CREATE,
        )
    }
    .map(|pointer| {
        if pointer.is_null() {
            return None;
        }
        let value = unsafe { &*pointer };
        unsafe {
            capture_av1_dictionary(
                value.p_std_sequence_header,
                std::ptr::null(),
                0,
                std::ptr::null(),
            )
        }
    })
    .transpose_option()?;
    let encode_h264 = unsafe {
        chain_find::<vk::VideoEncodeH264SessionParametersCreateInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_CREATE,
        )
    }
    .map(|pointer| unsafe { h264_encode_create(pointer) })
    .transpose_option()?;
    let encode_h265 = unsafe {
        chain_find::<vk::VideoEncodeH265SessionParametersCreateInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_CREATE,
        )
    }
    .map(|pointer| unsafe { h265_encode_create(pointer) })
    .transpose_option()?;
    let encode_av1 = unsafe {
        chain_find::<VideoEncodeAv1SessionParametersCreateInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_PARAMETERS_CREATE_INFO_KHR,
        )
    }
    .map(|pointer| {
        if pointer.is_null() {
            return None;
        }
        let value = unsafe { &*pointer };
        unsafe {
            capture_av1_dictionary(
                value.p_std_sequence_header,
                value.p_std_decoder_model_info,
                value.std_operating_point_count,
                value.p_std_operating_points,
            )
        }
    })
    .transpose_option()?;
    let quality_level = unsafe {
        chain_find::<vk::VideoEncodeQualityLevelInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO,
        )
    }
    .map(|info| unsafe { (*info).quality_level });
    let quantization_map_texel_size = unsafe {
        chain_find::<VideoEncodeQuantizationMapSessionParametersCreateInfoKhr>(
            info.p_next,
            ST_VIDEO_ENCODE_QUANTIZATION_MAP_SESSION_PARAMETERS_CREATE,
        )
    }
    .map(|info| {
        let info = unsafe { &*info };
        [
            info.quantization_map_texel_size.width,
            info.quantization_map_texel_size.height,
        ]
    });
    Some(VideoSessionParameters {
        session,
        template,
        flags: info.flags.as_raw(),
        quality_level,
        quantization_map_texel_size,
        decode_h264,
        decode_h265,
        decode_av1,
        encode_h264,
        encode_h265,
        encode_av1,
    })
}

trait OptionExt<T> {
    fn transpose_option(self) -> Option<Option<T>>;
}

impl<T> OptionExt<T> for Option<Option<T>> {
    fn transpose_option(self) -> Option<Option<T>> {
        match self {
            Some(value) => value.map(Some),
            None => Some(None),
        }
    }
}

pub unsafe fn capture_session_parameters_update(
    info: &vk::VideoSessionParametersUpdateInfoKHR<'_>,
) -> Option<VideoSessionParametersUpdate> {
    let allowed = [
        ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_ADD,
        ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_ADD,
        ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_ADD,
        ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_ADD,
    ];
    if !unsafe {
        chain_check(
            info.p_next,
            &allowed,
            "VkVideoSessionParametersUpdateInfoKHR",
        )
    } {
        return None;
    }
    let decode_h264 = unsafe {
        chain_find::<vk::VideoDecodeH264SessionParametersAddInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_ADD,
        )
    }
    .map(|pointer| unsafe { capture_h264_add(pointer) })
    .transpose_option()?;
    let decode_h265 = unsafe {
        chain_find::<vk::VideoDecodeH265SessionParametersAddInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_ADD,
        )
    }
    .map(|pointer| unsafe { capture_h265_add(pointer) })
    .transpose_option()?;
    let encode_h264 = unsafe {
        chain_find::<vk::VideoEncodeH264SessionParametersAddInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_ADD,
        )
    }
    .map(|pointer| unsafe { capture_h264_encode_add(pointer) })
    .transpose_option()?;
    let encode_h265 = unsafe {
        chain_find::<vk::VideoEncodeH265SessionParametersAddInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_ADD,
        )
    }
    .map(|pointer| unsafe { capture_h265_encode_add(pointer) })
    .transpose_option()?;
    Some(VideoSessionParametersUpdate {
        update_sequence_count: info.update_sequence_count,
        decode_h264,
        decode_h265,
        encode_h264,
        encode_h265,
    })
}

fn capture_picture_resource(
    resource: &vk::VideoPictureResourceInfoKHR<'_>,
) -> VideoPictureResource {
    VideoPictureResource {
        coded_offset: [resource.coded_offset.x, resource.coded_offset.y],
        coded_extent: [resource.coded_extent.width, resource.coded_extent.height],
        base_array_layer: resource.base_array_layer,
        image_view: view_id(resource.image_view_binding),
    }
}

unsafe fn capture_dpb_slot(
    p_next: *const c_void,
    allowed: &[i32],
    subject: &str,
) -> Option<Option<VideoDpbSlot>> {
    if !unsafe { chain_check(p_next, allowed, subject) } {
        return None;
    }
    if let Some(info) = unsafe {
        chain_find::<vk::VideoDecodeH264DpbSlotInfoKHR>(p_next, ST_VIDEO_DECODE_H264_DPB_SLOT_INFO)
    } {
        let info = unsafe { &*info };
        return Some(Some(VideoDpbSlot::DecodeH264(unsafe {
            h264_decode_reference_info(info.p_std_reference_info)?
        })));
    }
    if let Some(info) = unsafe {
        chain_find::<vk::VideoDecodeH265DpbSlotInfoKHR>(p_next, ST_VIDEO_DECODE_H265_DPB_SLOT_INFO)
    } {
        let info = unsafe { &*info };
        return Some(Some(VideoDpbSlot::DecodeH265(unsafe {
            h265_decode_reference_info(info.p_std_reference_info)?
        })));
    }
    if let Some(info) = unsafe {
        chain_find::<vk::VideoDecodeAV1DpbSlotInfoKHR>(p_next, ST_VIDEO_DECODE_AV1_DPB_SLOT_INFO)
    } {
        let info = unsafe { &*info };
        return Some(Some(VideoDpbSlot::DecodeAv1(unsafe {
            av1_decode_reference_info(info.p_std_reference_info)?
        })));
    }
    if let Some(info) = unsafe {
        chain_find::<vk::VideoEncodeH264DpbSlotInfoKHR>(p_next, ST_VIDEO_ENCODE_H264_DPB_SLOT_INFO)
    } {
        let info = unsafe { &*info };
        return Some(Some(VideoDpbSlot::EncodeH264(unsafe {
            h264_encode_reference_info(info.p_std_reference_info)?
        })));
    }
    if let Some(info) = unsafe {
        chain_find::<vk::VideoEncodeH265DpbSlotInfoKHR>(p_next, ST_VIDEO_ENCODE_H265_DPB_SLOT_INFO)
    } {
        let info = unsafe { &*info };
        return Some(Some(VideoDpbSlot::EncodeH265(unsafe {
            h265_encode_reference_info(info.p_std_reference_info)?
        })));
    }
    if let Some(info) = unsafe {
        chain_find::<VideoEncodeAv1DpbSlotInfoKhr>(
            p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_DPB_SLOT_INFO_KHR,
        )
    } {
        let info = unsafe { &*info };
        return Some(Some(VideoDpbSlot::EncodeAv1(unsafe {
            av1_encode_reference_info(info.p_std_reference_info)?
        })));
    }
    Some(None)
}

unsafe fn capture_reference_slot(
    slot: &vk::VideoReferenceSlotInfoKHR<'_>,
    subject: &str,
) -> Option<VideoReferenceSlot> {
    let allowed = [
        ST_VIDEO_DECODE_H264_DPB_SLOT_INFO,
        ST_VIDEO_DECODE_H265_DPB_SLOT_INFO,
        ST_VIDEO_DECODE_AV1_DPB_SLOT_INFO,
        ST_VIDEO_ENCODE_H264_DPB_SLOT_INFO,
        ST_VIDEO_ENCODE_H265_DPB_SLOT_INFO,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_DPB_SLOT_INFO_KHR,
        STRUCTURE_TYPE_VIDEO_REFERENCE_INTRA_REFRESH_INFO_KHR,
    ];
    let picture = if slot.p_picture_resource.is_null() {
        None
    } else {
        let resource = unsafe { &*slot.p_picture_resource };
        Some(capture_picture_resource(resource))
    };
    let codec = unsafe { capture_dpb_slot(slot.p_next, &allowed, subject) }?;
    let dirty_intra_refresh_regions = unsafe {
        chain_find::<VideoReferenceIntraRefreshInfoKhr>(
            slot.p_next,
            STRUCTURE_TYPE_VIDEO_REFERENCE_INTRA_REFRESH_INFO_KHR,
        )
    }
    .map(|info| unsafe { (*info).dirty_intra_refresh_regions });
    Some(VideoReferenceSlot {
        slot_index: slot.slot_index,
        picture,
        codec,
        dirty_intra_refresh_regions,
    })
}

unsafe fn capture_reference_slots(
    count: u32,
    pointer: *const vk::VideoReferenceSlotInfoKHR<'_>,
    subject: &str,
) -> Option<Vec<VideoReferenceSlot>> {
    if count == 0 {
        return Some(Vec::new());
    }
    if pointer.is_null() {
        state::blocker_now(format!(
            "{subject} reported {count} reference slots but carried no pointer"
        ));
        return None;
    }
    let slots = unsafe { std::slice::from_raw_parts(pointer, count as usize) };
    let mut output = Vec::with_capacity(slots.len());
    for slot in slots {
        output.push(unsafe { capture_reference_slot(slot, subject) }?);
    }
    Some(output)
}

fn rate_control_layer_allowed() -> [i32; 3] {
    [
        ST_VIDEO_ENCODE_H264_RATE_CONTROL_LAYER_INFO,
        ST_VIDEO_ENCODE_H265_RATE_CONTROL_LAYER_INFO,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_LAYER_INFO_KHR,
    ]
}

unsafe fn capture_layer_bounds(
    use_min: bool,
    min_i: i32,
    min_p: i32,
    min_b: i32,
    use_max: bool,
    max_i: i32,
    max_p: i32,
    max_b: i32,
    use_max_frame_size: bool,
    frame_i: u32,
    frame_p: u32,
    frame_b: u32,
) -> VideoRateControlLayerBounds {
    VideoRateControlLayerBounds {
        use_min,
        min_i,
        min_p,
        min_b,
        use_max,
        max_i,
        max_p,
        max_b,
        use_max_frame_size,
        frame_i,
        frame_p,
        frame_b,
    }
}

unsafe fn capture_rate_control_layer(
    layer: &vk::VideoEncodeRateControlLayerInfoKHR<'_>,
) -> Option<VideoRateControlLayer> {
    let allowed = rate_control_layer_allowed();
    if !unsafe {
        chain_check(
            layer.p_next,
            &allowed,
            "VkVideoEncodeRateControlLayerInfoKHR",
        )
    } {
        return None;
    }
    let codec = if let Some(info) = unsafe {
        chain_find::<vk::VideoEncodeH264RateControlLayerInfoKHR>(
            layer.p_next,
            ST_VIDEO_ENCODE_H264_RATE_CONTROL_LAYER_INFO,
        )
    } {
        let info = unsafe { &*info };
        Some(VideoRateControlLayerCodec::H264(unsafe {
            capture_layer_bounds(
                info.use_min_qp != 0,
                info.min_qp.qp_i,
                info.min_qp.qp_p,
                info.min_qp.qp_b,
                info.use_max_qp != 0,
                info.max_qp.qp_i,
                info.max_qp.qp_p,
                info.max_qp.qp_b,
                info.use_max_frame_size != 0,
                info.max_frame_size.frame_i_size,
                info.max_frame_size.frame_p_size,
                info.max_frame_size.frame_b_size,
            )
        }))
    } else if let Some(info) = unsafe {
        chain_find::<vk::VideoEncodeH265RateControlLayerInfoKHR>(
            layer.p_next,
            ST_VIDEO_ENCODE_H265_RATE_CONTROL_LAYER_INFO,
        )
    } {
        let info = unsafe { &*info };
        Some(VideoRateControlLayerCodec::H265(unsafe {
            capture_layer_bounds(
                info.use_min_qp != 0,
                info.min_qp.qp_i,
                info.min_qp.qp_p,
                info.min_qp.qp_b,
                info.use_max_qp != 0,
                info.max_qp.qp_i,
                info.max_qp.qp_p,
                info.max_qp.qp_b,
                info.use_max_frame_size != 0,
                info.max_frame_size.frame_i_size,
                info.max_frame_size.frame_p_size,
                info.max_frame_size.frame_b_size,
            )
        }))
    } else if let Some(info) = unsafe {
        chain_find::<VideoEncodeAv1RateControlLayerInfoKhr>(
            layer.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_LAYER_INFO_KHR,
        )
    } {
        let info = unsafe { &*info };
        Some(VideoRateControlLayerCodec::Av1(unsafe {
            capture_layer_bounds(
                info.use_min_q_index != 0,
                info.min_q_index.intra_q_index as i32,
                info.min_q_index.predictive_q_index as i32,
                info.min_q_index.bipredictive_q_index as i32,
                info.use_max_q_index != 0,
                info.max_q_index.intra_q_index as i32,
                info.max_q_index.predictive_q_index as i32,
                info.max_q_index.bipredictive_q_index as i32,
                info.use_max_frame_size != 0,
                info.max_frame_size.intra_frame_size,
                info.max_frame_size.predictive_frame_size,
                info.max_frame_size.bipredictive_frame_size,
            )
        }))
    } else {
        None
    };
    Some(VideoRateControlLayer {
        average_bitrate: layer.average_bitrate,
        max_bitrate: layer.max_bitrate,
        frame_rate_numerator: layer.frame_rate_numerator,
        frame_rate_denominator: layer.frame_rate_denominator,
        codec,
    })
}

unsafe fn capture_rate_control_info(
    info: &vk::VideoEncodeRateControlInfoKHR<'_>,
) -> Option<VideoEncodeRateControl> {
    let layers = if info.layer_count == 0 {
        Vec::new()
    } else if info.p_layers.is_null() {
        state::blocker_now(
            "VkVideoEncodeRateControlInfoKHR declared layers without a layer pointer".to_owned(),
        );
        return None;
    } else {
        let layers =
            unsafe { std::slice::from_raw_parts(info.p_layers, info.layer_count as usize) };
        let mut output = Vec::with_capacity(layers.len());
        for layer in layers {
            output.push(unsafe { capture_rate_control_layer(layer) }?);
        }
        output
    };
    Some(VideoEncodeRateControl {
        flags: info.flags.as_raw(),
        rate_control_mode: info.rate_control_mode.as_raw(),
        layers,
        virtual_buffer_size_in_ms: info.virtual_buffer_size_in_ms,
        initial_virtual_buffer_size_in_ms: info.initial_virtual_buffer_size_in_ms,
    })
}

unsafe fn capture_rate_control_state(
    p_next: *const c_void,
    subject: &str,
) -> Option<VideoRateControlState> {
    let mut state = VideoRateControlState::default();
    if let Some(info) = unsafe {
        chain_find::<vk::VideoEncodeRateControlInfoKHR>(p_next, ST_VIDEO_ENCODE_RATE_CONTROL)
    } {
        state.rate_control = Some(unsafe { capture_rate_control_info(&*info) }?);
    }
    if let Some(info) = unsafe {
        chain_find::<vk::VideoEncodeH264RateControlInfoKHR>(
            p_next,
            ST_VIDEO_ENCODE_H264_RATE_CONTROL_INFO,
        )
    } {
        let info = unsafe { &*info };
        state.h264 = Some(VideoRateControl {
            flags: info.flags.as_raw(),
            gop_frame_count: info.gop_frame_count,
            period: info.idr_period,
            consecutive_b_frame_count: info.consecutive_b_frame_count,
            temporal_layer_count: info.temporal_layer_count,
        });
    }
    if let Some(info) = unsafe {
        chain_find::<vk::VideoEncodeH265RateControlInfoKHR>(
            p_next,
            ST_VIDEO_ENCODE_H265_RATE_CONTROL_INFO,
        )
    } {
        let info = unsafe { &*info };
        state.h265 = Some(VideoRateControl {
            flags: info.flags.as_raw(),
            gop_frame_count: info.gop_frame_count,
            period: info.idr_period,
            consecutive_b_frame_count: info.consecutive_b_frame_count,
            temporal_layer_count: info.sub_layer_count,
        });
    }
    if let Some(info) = unsafe {
        chain_find::<VideoEncodeAv1RateControlInfoKhr>(
            p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_INFO_KHR,
        )
    } {
        let info = unsafe { &*info };
        state.av1 = Some(VideoRateControl {
            flags: info.flags,
            gop_frame_count: info.gop_frame_count,
            period: info.key_frame_period,
            consecutive_b_frame_count: info.consecutive_bipredictive_frame_count,
            temporal_layer_count: info.temporal_layer_count,
        });
    }
    let _ = subject;
    Some(state)
}

pub unsafe fn capture_begin(info: &vk::VideoBeginCodingInfoKHR<'_>) -> Option<VideoBeginCoding> {
    let allowed = [
        ST_VIDEO_ENCODE_RATE_CONTROL,
        ST_VIDEO_ENCODE_H264_RATE_CONTROL_INFO,
        ST_VIDEO_ENCODE_H265_RATE_CONTROL_INFO,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_INFO_KHR,
        ST_VIDEO_ENCODE_H264_GOP_REMAINING,
        ST_VIDEO_ENCODE_H265_GOP_REMAINING,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_GOP_REMAINING_FRAME_INFO_KHR,
    ];
    if !unsafe { chain_check(info.p_next, &allowed, "VkVideoBeginCodingInfoKHR") } {
        return None;
    }
    let session = session_id(info.video_session);
    if session.is_none() {
        state::blocker_now(
            "vkCmdBeginVideoCodingKHR named a video session whose creation the capture did not record"
                .to_owned(),
        );
        return None;
    }
    let parameters = if info.video_session_parameters.is_null() {
        None
    } else {
        let id = session_parameters_id(info.video_session_parameters);
        if id.is_none() {
            state::blocker_now(
                "vkCmdBeginVideoCodingKHR named video session parameters whose creation the capture did not record"
                    .to_owned(),
            );
            return None;
        }
        Some(id)
    };
    let reference_slots = unsafe {
        capture_reference_slots(
            info.reference_slot_count,
            info.p_reference_slots,
            "vkCmdBeginVideoCodingKHR",
        )
    }?;
    let rate_control =
        unsafe { capture_rate_control_state(info.p_next, "VkVideoBeginCodingInfoKHR") }?;
    let gop_remaining = if let Some(remaining) = unsafe {
        chain_find::<vk::VideoEncodeH264GopRemainingFrameInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H264_GOP_REMAINING,
        )
    } {
        let remaining = unsafe { &*remaining };
        Some(VideoGopRemaining::H264 {
            use_remaining: remaining.use_gop_remaining_frames != 0,
            i: remaining.gop_remaining_i,
            p: remaining.gop_remaining_p,
            b: remaining.gop_remaining_b,
        })
    } else if let Some(remaining) = unsafe {
        chain_find::<vk::VideoEncodeH265GopRemainingFrameInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H265_GOP_REMAINING,
        )
    } {
        let remaining = unsafe { &*remaining };
        Some(VideoGopRemaining::H265 {
            use_remaining: remaining.use_gop_remaining_frames != 0,
            i: remaining.gop_remaining_i,
            p: remaining.gop_remaining_p,
            b: remaining.gop_remaining_b,
        })
    } else if let Some(remaining) = unsafe {
        chain_find::<VideoEncodeAv1GopRemainingFrameInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_GOP_REMAINING_FRAME_INFO_KHR,
        )
    } {
        let remaining = unsafe { &*remaining };
        Some(VideoGopRemaining::Av1 {
            use_remaining: remaining.use_gop_remaining_frames != 0,
            intra: remaining.gop_remaining_intra,
            predictive: remaining.gop_remaining_predictive,
            bipredictive: remaining.gop_remaining_bipredictive,
        })
    } else {
        None
    };
    Some(VideoBeginCoding {
        flags: info.flags.as_raw(),
        session,
        parameters,
        reference_slots,
        rate_control,
        gop_remaining,
    })
}

pub unsafe fn capture_control(
    info: &vk::VideoCodingControlInfoKHR<'_>,
) -> Option<VideoCodingControl> {
    let allowed = [
        ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO,
        ST_VIDEO_ENCODE_RATE_CONTROL,
        ST_VIDEO_ENCODE_H264_RATE_CONTROL_INFO,
        ST_VIDEO_ENCODE_H265_RATE_CONTROL_INFO,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_INFO_KHR,
    ];
    if !unsafe { chain_check(info.p_next, &allowed, "VkVideoCodingControlInfoKHR") } {
        return None;
    }
    let quality_level = unsafe {
        chain_find::<vk::VideoEncodeQualityLevelInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO,
        )
    }
    .map(|info| unsafe { (*info).quality_level });
    let rate_control =
        unsafe { capture_rate_control_state(info.p_next, "VkVideoCodingControlInfoKHR") }?;
    Some(VideoCodingControl {
        flags: info.flags.as_raw(),
        quality_level,
        rate_control,
    })
}

pub unsafe fn capture_decode(info: &vk::VideoDecodeInfoKHR<'_>) -> Option<VideoDecode> {
    let allowed = [
        ST_VIDEO_DECODE_H264_PICTURE_INFO,
        ST_VIDEO_DECODE_H265_PICTURE_INFO,
        ST_VIDEO_DECODE_AV1_PICTURE_INFO,
        STRUCTURE_TYPE_VIDEO_DECODE_VP9_PICTURE_INFO_KHR,
        ST_VIDEO_INLINE_QUERY_INFO,
        STRUCTURE_TYPE_VIDEO_DECODE_H264_INLINE_SESSION_PARAMETERS_INFO_KHR,
        STRUCTURE_TYPE_VIDEO_DECODE_H265_INLINE_SESSION_PARAMETERS_INFO_KHR,
        STRUCTURE_TYPE_VIDEO_DECODE_AV1_INLINE_SESSION_PARAMETERS_INFO_KHR,
    ];
    if !unsafe { chain_check(info.p_next, &allowed, "VkVideoDecodeInfoKHR") } {
        return None;
    }
    let src_buffer = if info.src_buffer.is_null() {
        state::blocker_now("VkVideoDecodeInfoKHR carried no source bitstream buffer".to_owned());
        return None;
    } else {
        state::object_id_of(ObjectKind::Buffer, info.src_buffer.as_raw() as usize)
    };
    let dst_picture = capture_picture_resource(&info.dst_picture_resource);
    let setup_reference_slot = if info.p_setup_reference_slot.is_null() {
        None
    } else {
        let slot = unsafe { &*info.p_setup_reference_slot };
        Some(unsafe { capture_reference_slot(slot, "VkVideoDecodeInfoKHR") }?)
    };
    let reference_slots = unsafe {
        capture_reference_slots(
            info.reference_slot_count,
            info.p_reference_slots,
            "VkVideoDecodeInfoKHR",
        )
    }?;
    let picture = if let Some(picture_info) = unsafe {
        chain_find::<vk::VideoDecodeH264PictureInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_H264_PICTURE_INFO,
        )
    } {
        let picture_info = unsafe { &*picture_info };
        let std_picture = unsafe { h264_decode_picture_info(picture_info.p_std_picture_info) }?;
        let slice_offsets = if picture_info.slice_count == 0 {
            Vec::new()
        } else if picture_info.p_slice_offsets.is_null() {
            state::blocker_now(
                "VkVideoDecodeH264PictureInfoKHR declared slices without a slice offset pointer"
                    .to_owned(),
            );
            return None;
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    picture_info.p_slice_offsets,
                    picture_info.slice_count as usize,
                )
            }
            .to_vec()
        };
        VideoDecodePicture::H264(VideoDecodeH264Picture {
            std_picture,
            slice_offsets,
        })
    } else if let Some(picture_info) = unsafe {
        chain_find::<vk::VideoDecodeH265PictureInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_H265_PICTURE_INFO,
        )
    } {
        let picture_info = unsafe { &*picture_info };
        let std_picture = unsafe { h265_decode_picture_info(picture_info.p_std_picture_info) }?;
        let slice_segment_offsets = if picture_info.slice_segment_count == 0 {
            Vec::new()
        } else if picture_info.p_slice_segment_offsets.is_null() {
            state::blocker_now(
                "VkVideoDecodeH265PictureInfoKHR declared slices without a slice segment offset pointer"
                    .to_owned(),
            );
            return None;
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    picture_info.p_slice_segment_offsets,
                    picture_info.slice_segment_count as usize,
                )
            }
            .to_vec()
        };
        VideoDecodePicture::H265(VideoDecodeH265Picture {
            std_picture,
            slice_segment_offsets,
        })
    } else if let Some(picture_info) = unsafe {
        chain_find::<vk::VideoDecodeAV1PictureInfoKHR>(
            info.p_next,
            ST_VIDEO_DECODE_AV1_PICTURE_INFO,
        )
    } {
        let picture_info = unsafe { &*picture_info };
        let std_picture = unsafe { av1_decode_picture_info(picture_info.p_std_picture_info) }?;
        let tile_offsets = if picture_info.tile_count == 0 {
            Vec::new()
        } else if picture_info.p_tile_offsets.is_null() || picture_info.p_tile_sizes.is_null() {
            state::blocker_now(
                "VkVideoDecodeAV1PictureInfoKHR declared tiles without offset or size pointers"
                    .to_owned(),
            );
            return None;
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    picture_info.p_tile_offsets,
                    picture_info.tile_count as usize,
                )
            }
            .to_vec()
        };
        let tile_sizes = if picture_info.tile_count == 0 {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    picture_info.p_tile_sizes,
                    picture_info.tile_count as usize,
                )
            }
            .to_vec()
        };
        VideoDecodePicture::Av1(VideoDecodeAv1Picture {
            std_picture,
            reference_name_slot_indices: picture_info.reference_name_slot_indices,
            frame_header_offset: picture_info.frame_header_offset,
            tile_offsets,
            tile_sizes,
        })
    } else if let Some(picture_info) = unsafe {
        chain_find::<VideoDecodeVp9PictureInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_DECODE_VP9_PICTURE_INFO_KHR,
        )
    } {
        let picture_info = unsafe { &*picture_info };
        let std_picture = unsafe { vp9_decode_picture_info(picture_info.p_std_picture_info) }?;
        VideoDecodePicture::Vp9(VideoDecodeVp9Picture {
            std_picture,
            reference_name_slot_indices: picture_info.reference_name_slot_indices,
            uncompressed_header_offset: picture_info.uncompressed_header_offset,
            compressed_header_offset: picture_info.compressed_header_offset,
            tiles_offset: picture_info.tiles_offset,
        })
    } else {
        state::blocker_now(
            "VkVideoDecodeInfoKHR carried no codec picture information lampas models".to_owned(),
        );
        return None;
    };
    let inline_query = unsafe {
        chain_find::<vk::VideoInlineQueryInfoKHR>(info.p_next, ST_VIDEO_INLINE_QUERY_INFO)
    }
    .map(|query| {
        let query = unsafe { &*query };
        VideoInlineQuery {
            query_pool: if query.query_pool.is_null() {
                ObjectId::NONE
            } else {
                state::object_id_of(ObjectKind::QueryPool, query.query_pool.as_raw() as usize)
            },
            first_query: query.first_query,
            query_count: query.query_count,
        }
    });
    let inline_parameters = if let Some(parameters) = unsafe {
        chain_find::<VideoDecodeH264InlineSessionParametersInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_DECODE_H264_INLINE_SESSION_PARAMETERS_INFO_KHR,
        )
    } {
        let parameters = unsafe { &*parameters };
        Some(VideoInlineSessionParameters::H264 {
            sps: unsafe { optional_child(parameters.p_std_sps, |p| h264_sps_array(p, 1)) },
            pps: unsafe { optional_child(parameters.p_std_pps, |p| h264_pps_array(p, 1)) },
        })
    } else if let Some(parameters) = unsafe {
        chain_find::<VideoDecodeH265InlineSessionParametersInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_DECODE_H265_INLINE_SESSION_PARAMETERS_INFO_KHR,
        )
    } {
        let parameters = unsafe { &*parameters };
        Some(VideoInlineSessionParameters::H265 {
            vps: unsafe { optional_child(parameters.p_std_vps, |p| h265_vps_array(p, 1)) },
            sps: unsafe { optional_child(parameters.p_std_sps, |p| h265_sps_array(p, 1)) },
            pps: unsafe { optional_child(parameters.p_std_pps, |p| h265_pps_array(p, 1)) },
        })
    } else if let Some(parameters) = unsafe {
        chain_find::<VideoDecodeAv1InlineSessionParametersInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_DECODE_AV1_INLINE_SESSION_PARAMETERS_INFO_KHR,
        )
    } {
        let parameters = unsafe { &*parameters };
        Some(VideoInlineSessionParameters::Av1 {
            sequence_header: unsafe {
                optional_child(parameters.p_std_sequence_header, |p| av1_sequence_header(p))
            },
        })
    } else {
        None
    };
    Some(VideoDecode {
        flags: info.flags.as_raw(),
        src_buffer,
        src_buffer_offset: info.src_buffer_offset,
        src_buffer_range: info.src_buffer_range,
        dst_picture,
        setup_reference_slot,
        reference_slots,
        picture,
        inline_query,
        inline_parameters,
    })
}

pub unsafe fn capture_encode(info: &vk::VideoEncodeInfoKHR<'_>) -> Option<VideoEncode> {
    let allowed = [
        ST_VIDEO_ENCODE_H264_PICTURE_INFO,
        ST_VIDEO_ENCODE_H265_PICTURE_INFO,
        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PICTURE_INFO_KHR,
        ST_VIDEO_INLINE_QUERY_INFO,
        STRUCTURE_TYPE_VIDEO_ENCODE_INTRA_REFRESH_INFO_KHR,
        STRUCTURE_TYPE_VIDEO_ENCODE_QUANTIZATION_MAP_INFO_KHR,
        STRUCTURE_TYPE_VIDEO_ENCODE_RATE_LIMITED_QUANTIZATION_MAP_INFO_NV,
        STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_INFO_NV,
    ];
    if !unsafe { chain_check(info.p_next, &allowed, "VkVideoEncodeInfoKHR") } {
        return None;
    }
    let dst_buffer = if info.dst_buffer.is_null() {
        state::blocker_now(
            "VkVideoEncodeInfoKHR carried no destination bitstream buffer".to_owned(),
        );
        return None;
    } else {
        state::object_id_of(ObjectKind::Buffer, info.dst_buffer.as_raw() as usize)
    };
    let src_picture = capture_picture_resource(&info.src_picture_resource);
    let setup_reference_slot = if info.p_setup_reference_slot.is_null() {
        None
    } else {
        let slot = unsafe { &*info.p_setup_reference_slot };
        Some(unsafe { capture_reference_slot(slot, "VkVideoEncodeInfoKHR") }?)
    };
    let reference_slots = unsafe {
        capture_reference_slots(
            info.reference_slot_count,
            info.p_reference_slots,
            "VkVideoEncodeInfoKHR",
        )
    }?;
    let picture = if let Some(picture_info) = unsafe {
        chain_find::<vk::VideoEncodeH264PictureInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H264_PICTURE_INFO,
        )
    } {
        let picture_info = unsafe { &*picture_info };
        let std_picture = unsafe { h264_encode_picture_info(picture_info.p_std_picture_info) }?;
        let slices = if picture_info.nalu_slice_entry_count == 0 {
            Vec::new()
        } else if picture_info.p_nalu_slice_entries.is_null() {
            state::blocker_now(
                "VkVideoEncodeH264PictureInfoKHR declared slices without a slice pointer"
                    .to_owned(),
            );
            return None;
        } else {
            let entries = unsafe {
                std::slice::from_raw_parts(
                    picture_info.p_nalu_slice_entries,
                    picture_info.nalu_slice_entry_count as usize,
                )
            };
            let mut slices = Vec::with_capacity(entries.len());
            for entry in entries {
                slices.push(VideoEncodeH264Slice {
                    constant_qp: entry.constant_qp,
                    slice_header: unsafe { h264_encode_slice_header(entry.p_std_slice_header) }?,
                });
            }
            slices
        };
        VideoEncodePicture::H264(VideoEncodeH264Picture {
            std_picture,
            generate_prefix_nalu: picture_info.generate_prefix_nalu != 0,
            slices,
        })
    } else if let Some(picture_info) = unsafe {
        chain_find::<vk::VideoEncodeH265PictureInfoKHR>(
            info.p_next,
            ST_VIDEO_ENCODE_H265_PICTURE_INFO,
        )
    } {
        let picture_info = unsafe { &*picture_info };
        let std_picture = unsafe { h265_encode_picture_info(picture_info.p_std_picture_info) }?;
        let slices = if picture_info.nalu_slice_segment_entry_count == 0 {
            Vec::new()
        } else if picture_info.p_nalu_slice_segment_entries.is_null() {
            state::blocker_now(
                "VkVideoEncodeH265PictureInfoKHR declared slices without a slice pointer"
                    .to_owned(),
            );
            return None;
        } else {
            let entries = unsafe {
                std::slice::from_raw_parts(
                    picture_info.p_nalu_slice_segment_entries,
                    picture_info.nalu_slice_segment_entry_count as usize,
                )
            };
            let mut slices = Vec::with_capacity(entries.len());
            for entry in entries {
                slices.push(VideoEncodeH265Slice {
                    constant_qp: entry.constant_qp,
                    slice_header: unsafe {
                        h265_encode_slice_header(entry.p_std_slice_segment_header)
                    }?,
                });
            }
            slices
        };
        VideoEncodePicture::H265(VideoEncodeH265Picture {
            std_picture,
            slices,
        })
    } else if let Some(picture_info) = unsafe {
        chain_find::<VideoEncodeAv1PictureInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PICTURE_INFO_KHR,
        )
    } {
        let picture_info = unsafe { &*picture_info };
        let std_picture = unsafe { av1_encode_picture_info(picture_info.p_std_picture_info) }?;
        VideoEncodePicture::Av1(VideoEncodeAv1Picture {
            prediction_mode: picture_info.prediction_mode as u32,
            rate_control_group: picture_info.rate_control_group as u32,
            constant_q_index: picture_info.constant_q_index,
            std_picture,
            reference_name_slot_indices: picture_info.reference_name_slot_indices,
            primary_reference_cdf_only: picture_info.primary_reference_cdf_only != 0,
            generate_obu_extension_header: picture_info.generate_obu_extension_header != 0,
        })
    } else {
        state::blocker_now(
            "VkVideoEncodeInfoKHR carried no codec picture information lampas models".to_owned(),
        );
        return None;
    };
    let inline_query = unsafe {
        chain_find::<vk::VideoInlineQueryInfoKHR>(info.p_next, ST_VIDEO_INLINE_QUERY_INFO)
    }
    .map(|query| {
        let query = unsafe { &*query };
        VideoInlineQuery {
            query_pool: if query.query_pool.is_null() {
                ObjectId::NONE
            } else {
                state::object_id_of(ObjectKind::QueryPool, query.query_pool.as_raw() as usize)
            },
            first_query: query.first_query,
            query_count: query.query_count,
        }
    });
    let intra_refresh = unsafe {
        chain_find::<VideoEncodeIntraRefreshInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_INTRA_REFRESH_INFO_KHR,
        )
    }
    .map(|refresh| {
        let refresh = unsafe { &*refresh };
        [
            refresh.intra_refresh_cycle_duration,
            refresh.intra_refresh_index,
        ]
    });
    let quantization_map = unsafe {
        chain_find::<VideoEncodeQuantizationMapInfoKhr>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_QUANTIZATION_MAP_INFO_KHR,
        )
    }
    .map(|map| {
        let map = unsafe { &*map };
        VideoQuantizationMap {
            view: view_id(map.quantization_map),
            extent: [
                map.quantization_map_extent.width,
                map.quantization_map_extent.height,
            ],
        }
    });
    let rate_limited_quantization_map = unsafe {
        chain_find::<VideoEncodeRateLimitedQuantizationMapInfoNv>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_RATE_LIMITED_QUANTIZATION_MAP_INFO_NV,
        )
    }
    .map(|info| unsafe { (*info).rate_limited != 0 });
    let downsampled = if let Some(downsampled) = unsafe {
        chain_find::<VideoEncodeDownsampledPicturesInfoNv>(
            info.p_next,
            STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_INFO_NV,
        )
    } {
        let downsampled = unsafe { &*downsampled };
        let pictures = if downsampled.downsampled_input_picture_count == 0 {
            Vec::new()
        } else if downsampled.p_downsampled_input_pictures.is_null() {
            state::blocker_now(
                "VkVideoEncodeDownsampledPicturesInfoNV declared pictures without a picture pointer"
                    .to_owned(),
            );
            return None;
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    downsampled.p_downsampled_input_pictures,
                    downsampled.downsampled_input_picture_count as usize,
                )
            }
            .iter()
            .map(capture_picture_resource)
            .collect()
        };
        Some(VideoDownsampledPictures {
            downsample_factors: downsampled.downsample_factors,
            pictures,
            filter_class: downsampled.filter_class as u32,
            reference_source: downsampled.reference_source,
            components: downsampled.components,
        })
    } else {
        None
    };
    Some(VideoEncode {
        flags: info.flags.as_raw(),
        dst_buffer,
        dst_buffer_offset: info.dst_buffer_offset,
        dst_buffer_range: info.dst_buffer_range,
        src_picture,
        setup_reference_slot,
        reference_slots,
        picture,
        inline_query,
        intra_refresh,
        quantization_map,
        rate_limited_quantization_map,
        downsampled,
        preceding_externally_encoded_bytes: info.preceding_externally_encoded_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::binary::{Reader, Writer};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Nested {
        first: u32,
        second: u32,
        child: *const u8,
    }

    #[test]
    fn captures_video_encode_feedback_query_pool_and_per_partition_feedback() {
        let codec = vk::VideoEncodeH264ProfileInfoKHR::default().std_profile_idc(100);
        let profile = vk::VideoProfileInfoKHR {
            p_next: (&codec as *const vk::VideoEncodeH264ProfileInfoKHR<'_>).cast(),
            video_codec_operation: vk::VideoCodecOperationFlagsKHR::ENCODE_H264,
            chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::TYPE_420,
            luma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::TYPE_8,
            chroma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::TYPE_8,
            ..Default::default()
        };
        let feedback = vk::QueryPoolVideoEncodeFeedbackCreateInfoKHR {
            p_next: (&profile as *const vk::VideoProfileInfoKHR<'_>).cast(),
            encode_feedback_flags: vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BUFFER_OFFSET
                | vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BYTES_WRITTEN,
            ..Default::default()
        };
        let per_partition = QueryPoolVideoEncodePerPartitionFeedbackCreateInfoKhr {
            s_type: ST_QUERY_POOL_VIDEO_ENCODE_PER_PARTITION_FEEDBACK_CREATE_INFO,
            p_next: (&feedback as *const vk::QueryPoolVideoEncodeFeedbackCreateInfoKHR<'_>).cast(),
            max_per_partition_feedback_entries: 4,
            per_partition_encode_feedback_flags: 0x1 | 0x2 | 0x4,
        };
        let info = vk::QueryPoolCreateInfo {
            p_next: (&per_partition
                as *const QueryPoolVideoEncodePerPartitionFeedbackCreateInfoKhr)
                .cast(),
            ..Default::default()
        };
        let captured =
            unsafe { capture_video_encode_feedback_query_pool(&info) }.expect("captured");
        assert_eq!(
            captured.profile.codec_operation,
            vk::VideoCodecOperationFlagsKHR::ENCODE_H264.as_raw()
        );
        assert_eq!(
            captured.profile.codec,
            VideoCodecProfile::EncodeH264 { profile_idc: 100 }
        );
        assert_eq!(
            captured.encode_feedback_flags,
            (vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BUFFER_OFFSET
                | vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BYTES_WRITTEN)
                .as_raw()
        );
        assert_eq!(captured.per_partition_feedback, Some((4, 0x1 | 0x2 | 0x4)));

        let no_partition = vk::QueryPoolCreateInfo {
            p_next: (&feedback as *const vk::QueryPoolVideoEncodeFeedbackCreateInfoKHR<'_>).cast(),
            ..Default::default()
        };
        let captured =
            unsafe { capture_video_encode_feedback_query_pool(&no_partition) }.expect("captured");
        assert_eq!(captured.per_partition_feedback, None);
    }

    #[test]
    fn std_blob_walker_captures_plain_arrays_and_nested_pointers() {
        assert!(plain(std::ptr::null::<u32>()).is_none());
        let value = 0x1122_3344_5566_7788u64;
        let blob = plain(&value).unwrap();
        assert_eq!(blob.stride, 8);
        assert_eq!(blob.count, 1);
        assert_eq!(blob.data, value.to_le_bytes());
        assert!(blob.pointers.is_empty());

        let values = [1u32, 2, 3];
        assert!(plain_array(values.as_ptr(), 0, "test").is_none());
        let array = plain_array(values.as_ptr(), values.len() as u32, "test").unwrap();
        assert_eq!(array.stride, 4);
        assert_eq!(array.count, 3);
        assert_eq!(array.data.len(), 12);
        assert_eq!(
            u32::from_le_bytes(array.data[4..8].try_into().unwrap()),
            values[1]
        );

        let child = plain(&value).unwrap();
        let nested = Nested {
            first: 1,
            second: 2,
            child: std::ptr::null(),
        };
        let mut blob = plain(&nested).unwrap();
        wire(&mut blob, offset_of!(Nested, child), Some(child.clone()));
        assert_eq!(blob.pointers.len(), 1);
        let offset = blob.pointers[0].offset as usize;
        assert_eq!(offset, offset_of!(Nested, child));
        assert_eq!(&blob.data[offset..offset + 8], &[0; 8]);
        assert_eq!(blob.pointers[0].target.as_deref(), Some(&child));

        let mut writer = Writer::new();
        lampas_model::vulkan::video::encode_std_blob(&mut writer, &blob).unwrap();
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        let decoded = lampas_model::vulkan::video::decode_std_blob(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded, blob);
    }
}
