use std::any::Any;
use std::ffi::c_void;

use ash::vk::{self, Handle};
use lampas_core::ObjectId;
use lampas_model::vulkan::video::*;
use lampas_model::vulkan::{
    QueryPool, StdBlob, VideoBeginCoding, VideoCodecProfile, VideoCodingControl, VideoDecode,
    VideoDecodePicture, VideoDpbSlot, VideoEncode, VideoEncodePicture, VideoGopRemaining,
    VideoInlineQuery, VideoInlineSessionParameters, VideoPictureResource, VideoProfile,
    VideoProfileUsage, VideoRateControlLayerBounds, VideoRateControlLayerCodec,
    VideoRateControlState, VideoReferenceSlot, VideoSession, VideoSessionParameters,
    VideoSessionParametersUpdate,
};

use crate::context::Context;
use crate::error::Error;
use crate::object::Scene;

fn check_vk(call: &'static str, result: vk::Result) -> Result<(), Error> {
    if result == vk::Result::SUCCESS {
        Ok(())
    } else {
        Err(Error::Vulkan {
            call,
            source: result,
        })
    }
}

const ST_VIDEO_PROFILE_INFO: i32 = 1_000_023_000;
const ST_VIDEO_SESSION_CREATE: i32 = 1_000_023_005;
const ST_VIDEO_SESSION_PARAMETERS_CREATE: i32 = 1_000_023_006;
const ST_VIDEO_SESSION_PARAMETERS_UPDATE: i32 = 1_000_023_007;
const ST_VIDEO_BEGIN_CODING: i32 = 1_000_023_008;
const ST_VIDEO_END_CODING: i32 = 1_000_023_009;
const ST_VIDEO_CODING_CONTROL: i32 = 1_000_023_010;
const ST_VIDEO_REFERENCE_SLOT: i32 = 1_000_023_011;
const ST_VIDEO_PICTURE_RESOURCE: i32 = 1_000_023_002;
const ST_VIDEO_DECODE_INFO: i32 = 1_000_024_000;
const ST_VIDEO_DECODE_USAGE: i32 = 1_000_024_002;
const ST_VIDEO_ENCODE_INFO: i32 = 1_000_299_000;
const ST_VIDEO_ENCODE_RATE_CONTROL: i32 = 1_000_299_001;
const ST_VIDEO_ENCODE_RATE_CONTROL_LAYER: i32 = 1_000_299_002;
const ST_VIDEO_ENCODE_USAGE: i32 = 1_000_299_004;
const ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO: i32 = 1_000_299_008;
const ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_CREATE: i32 = 1_000_038_001;
const ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_ADD: i32 = 1_000_038_002;
const ST_VIDEO_ENCODE_H264_PICTURE_INFO: i32 = 1_000_038_003;
const ST_VIDEO_ENCODE_H264_DPB_SLOT_INFO: i32 = 1_000_038_004;
const ST_VIDEO_ENCODE_H264_NALU_SLICE_INFO: i32 = 1_000_038_005;
const ST_VIDEO_ENCODE_H264_GOP_REMAINING: i32 = 1_000_038_006;
const ST_VIDEO_ENCODE_H264_PROFILE_INFO: i32 = 1_000_038_007;
const ST_VIDEO_ENCODE_H264_RATE_CONTROL_INFO: i32 = 1_000_038_008;
const ST_VIDEO_ENCODE_H264_RATE_CONTROL_LAYER_INFO: i32 = 1_000_038_009;
const ST_VIDEO_ENCODE_H264_SESSION_CREATE: i32 = 1_000_038_010;
const ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_CREATE: i32 = 1_000_039_001;
const ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_ADD: i32 = 1_000_039_002;
const ST_VIDEO_ENCODE_H265_PICTURE_INFO: i32 = 1_000_039_003;
const ST_VIDEO_ENCODE_H265_DPB_SLOT_INFO: i32 = 1_000_039_004;
const ST_VIDEO_ENCODE_H265_NALU_SLICE_SEGMENT_INFO: i32 = 1_000_039_005;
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
const ST_VIDEO_DECODE_VP9_PROFILE_INFO: i32 = 1_000_514_003;
const ST_VIDEO_DECODE_VP9_PICTURE_INFO: i32 = 1_000_514_002;
const ST_VIDEO_INLINE_QUERY_INFO: i32 = 1_000_515_001;
const ST_VIDEO_ENCODE_SESSION_INTRA_REFRESH_CREATE: i32 = 1_000_552_001;
const ST_VIDEO_ENCODE_INTRA_REFRESH_INFO: i32 = 1_000_552_002;
const ST_VIDEO_REFERENCE_INTRA_REFRESH_INFO: i32 = 1_000_552_003;
const ST_VIDEO_ENCODE_QUANTIZATION_MAP_INFO: i32 = 1_000_553_002;
const ST_VIDEO_ENCODE_QUANTIZATION_MAP_SESSION_PARAMETERS_CREATE: i32 = 1_000_553_005;
const ST_VIDEO_DECODE_H264_INLINE_SESSION_PARAMETERS_INFO: i32 = 1_000_586_001;
const ST_VIDEO_DECODE_H265_INLINE_SESSION_PARAMETERS_INFO: i32 = 1_000_586_002;
const ST_VIDEO_DECODE_AV1_INLINE_SESSION_PARAMETERS_INFO: i32 = 1_000_586_003;
const ST_VIDEO_ENCODE_PROFILE_RGB_CONVERSION: i32 = 1_000_390_002;
const ST_VIDEO_ENCODE_SESSION_RGB_CONVERSION_CREATE: i32 = 1_000_390_003;
const ST_QUERY_POOL_VIDEO_ENCODE_FEEDBACK_CREATE_INFO: i32 = 1_000_299_005;
const ST_QUERY_POOL_VIDEO_ENCODE_PER_PARTITION_FEEDBACK_CREATE_INFO: i32 = 1_000_598_002;
const ST_VIDEO_PROFILE_LIST_INFO: i32 = 1_000_023_013;

trait ChainNode: Any {
    fn p_next_mut(&mut self) -> &mut *const c_void;
}

struct Chain {
    nodes: Vec<Box<dyn Any>>,
}

impl Chain {
    fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn push_plain<T: 'static>(&mut self, node: T) -> *const c_void {
        let boxed: Box<dyn Any> = Box::new(node);
        let pointer =
            boxed.downcast_ref::<T>().expect("video plain node type") as *const T as *const c_void;
        self.nodes.push(boxed);
        pointer
    }

    fn push<T: ChainNode + 'static>(&mut self, mut node: T, head: *const c_void) -> *const c_void {
        *node.p_next_mut() = head;
        let mut boxed: Box<dyn Any> = Box::new(node);
        let pointer =
            boxed.downcast_mut::<T>().expect("video chain node type") as *const T as *const c_void;
        self.nodes.push(boxed);
        pointer
    }
}

macro_rules! node {
    ($name:ident { $($field:ident : $type:ty),* $(,)? }) => {
        #[repr(C)]
        struct $name {
            s_type: i32,
            p_next: *const c_void,
            $($field: $type),*
        }
        impl $name {
            fn new(s_type: i32 $(, $field: $type)*) -> Self {
                Self { s_type, p_next: std::ptr::null(), $($field),* }
            }
        }
        impl ChainNode for $name {
            fn p_next_mut(&mut self) -> &mut *const c_void {
                &mut self.p_next
            }
        }
    };
}

node!(ProfileInfo {
    codec_operation: u32,
    chroma_subsampling: u32,
    luma_bit_depth: u32,
    chroma_bit_depth: u32
});
node!(DecodeH264Profile {
    std_profile_idc: i32,
    picture_layout: u32
});
node!(DecodeH265Profile {
    std_profile_idc: i32
});
node!(DecodeAv1Profile {
    std_profile: i32,
    film_grain_support: u32
});
node!(DecodeVp9Profile { std_profile: i32 });
node!(EncodeH264Profile {
    std_profile_idc: i32
});
node!(EncodeH265Profile {
    std_profile_idc: i32
});
node!(EncodeAv1Profile { std_profile: i32 });
node!(DecodeUsage { usage_hints: u32 });
node!(EncodeUsage {
    usage_hints: u32,
    content_hints: u32,
    tuning_mode: i32
});
node!(ProfileRgbConversion { perform: u32 });
node!(SessionCreate {
    queue_family_index: u32,
    flags: u32,
    p_video_profile: *const c_void,
    picture_format: i32,
    max_coded_extent_width: u32,
    max_coded_extent_height: u32,
    reference_picture_format: i32,
    max_dpb_slots: u32,
    max_active_reference_pictures: u32,
    p_std_header_version: *const c_void
});
#[repr(C)]
struct ExtensionProperties {
    extension_name: [u8; 256],
    spec_version: u32,
}
node!(EncodeH264SessionCreate {
    use_max_level_idc: u32,
    max_level_idc: i32
});
node!(EncodeH265SessionCreate {
    use_max_level_idc: u32,
    max_level_idc: i32
});
node!(EncodeAv1SessionCreate {
    use_max_level: u32,
    max_level: i32
});
node!(IntraRefreshSessionCreate {
    intra_refresh_mode: i32
});
node!(SessionRgbConversion {
    rgb_model: u32,
    rgb_range: u32,
    x_chroma_offset: u32,
    y_chroma_offset: u32
});
node!(DownsampledSessionCreate {
    downsample_factors: u32
});
node!(SessionParametersCreate {
    flags: u32,
    video_session_parameters_template: u64,
    video_session: u64
});
node!(SessionParametersUpdate {
    update_sequence_count: u32
});
node!(H264ParametersCreate { max_std_sps_count: u32, max_std_pps_count: u32, p_parameters_add_info: *const c_void });
node!(H264ParametersAdd { std_sps_count: u32, p_std_sp_ss: *const c_void, std_pps_count: u32, p_std_pp_ss: *const c_void });
node!(H265ParametersCreate { max_std_vps_count: u32, max_std_sps_count: u32, max_std_pps_count: u32, p_parameters_add_info: *const c_void });
node!(H265ParametersAdd { std_vps_count: u32, p_std_vp_ss: *const c_void, std_sps_count: u32, p_std_sp_ss: *const c_void, std_pps_count: u32, p_std_pp_ss: *const c_void });
node!(Av1DecodeParametersCreate { p_std_sequence_header: *const c_void });
node!(Av1EncodeParametersCreate { p_std_sequence_header: *const c_void, p_std_decoder_model_info: *const c_void, std_operating_point_count: u32, p_std_operating_points: *const c_void });
node!(QualityLevelInfo { quality_level: u32 });
node!(QuantizationMapSessionParametersCreate {
    width: u32,
    height: u32
});
node!(PictureResource {
    coded_offset_x: i32,
    coded_offset_y: i32,
    coded_extent_width: u32,
    coded_extent_height: u32,
    base_array_layer: u32,
    image_view_binding: u64
});
node!(ReferenceSlot { slot_index: i32, p_picture_resource: *const c_void });
node!(DpbSlotInfo { p_std_reference_info: *const c_void });
node!(IntraRefreshReferenceInfo {
    dirty_intra_refresh_regions: u32
});
node!(InlineQueryInfo {
    query_pool: u64,
    first_query: u32,
    query_count: u32
});
node!(DecodeInfo {
    flags: u32,
    src_buffer: u64,
    src_buffer_offset: u64,
    src_buffer_range: u64,
    dst_picture_resource: PictureResource,
    p_setup_reference_slot: *const c_void,
    reference_slot_count: u32,
    p_reference_slots: *const c_void
});
node!(EncodeInfo {
    flags: u32,
    dst_buffer: u64,
    dst_buffer_offset: u64,
    dst_buffer_range: u64,
    src_picture_resource: PictureResource,
    p_setup_reference_slot: *const c_void,
    reference_slot_count: u32,
    p_reference_slots: *const c_void,
    preceding_externally_encoded_bytes: u32
});
node!(BeginCodingInfo { flags: u32, video_session: u64, video_session_parameters: u64, reference_slot_count: u32, p_reference_slots: *const c_void });
node!(ControlCodingInfo { flags: u32 });
node!(EndCodingInfo { flags: u32 });
node!(DecodeH264PictureInfo { p_std_picture_info: *const c_void, slice_count: u32, p_slice_offsets: *const u32 });
node!(DecodeH265PictureInfo { p_std_picture_info: *const c_void, slice_segment_count: u32, p_slice_segment_offsets: *const u32 });
node!(DecodeAv1PictureInfo { p_std_picture_info: *const c_void, reference_name_slot_indices: [i32; MAX_VIDEO_AV1_REFERENCES], frame_header_offset: u32, tile_count: u32, p_tile_offsets: *const u32, p_tile_sizes: *const u32 });
node!(DecodeVp9PictureInfo { p_std_picture_info: *const c_void, reference_name_slot_indices: [i32; MAX_VIDEO_VP9_REFERENCES], uncompressed_header_offset: u32, compressed_header_offset: u32, tiles_offset: u32 });
node!(DecodeH264InlineParameters { p_std_sps: *const c_void, p_std_pps: *const c_void });
node!(DecodeH265InlineParameters { p_std_vps: *const c_void, p_std_sps: *const c_void, p_std_pps: *const c_void });
node!(DecodeAv1InlineParameters { p_std_sequence_header: *const c_void });
node!(EncodeH264PictureInfo { nalu_slice_entry_count: u32, p_nalu_slice_entries: *const c_void, p_std_picture_info: *const c_void, generate_prefix_nalu: u32 });
node!(EncodeH264NaluSliceInfo { constant_qp: i32, p_std_slice_header: *const c_void });
node!(EncodeH265PictureInfo { nalu_slice_segment_entry_count: u32, p_nalu_slice_segment_entries: *const c_void, p_std_picture_info: *const c_void });
node!(EncodeH265NaluSliceInfo { constant_qp: i32, p_std_slice_segment_header: *const c_void });
node!(EncodeAv1PictureInfo { prediction_mode: i32, rate_control_group: i32, constant_q_index: u32, p_std_picture_info: *const c_void, reference_name_slot_indices: [i32; MAX_VIDEO_AV1_REFERENCES], primary_reference_cdf_only: u32, generate_obu_extension_header: u32 });
node!(RateControlInfo { flags: u32, rate_control_mode: u32, layer_count: u32, p_layers: *const c_void, virtual_buffer_size_in_ms: u32, initial_virtual_buffer_size_in_ms: u32 });
node!(RateControlLayerInfo {
    average_bitrate: u64,
    max_bitrate: u64,
    frame_rate_numerator: u32,
    frame_rate_denominator: u32
});
node!(RateControl {
    flags: u32,
    gop_frame_count: u32,
    idr_period: u32,
    consecutive_b_frame_count: u32,
    temporal_layer_count: u32
});
node!(H264RateControlLayer {
    use_min_qp: u32,
    min_qp_i: i32,
    min_qp_p: i32,
    min_qp_b: i32,
    use_max_qp: u32,
    max_qp_i: i32,
    max_qp_p: i32,
    max_qp_b: i32,
    use_max_frame_size: u32,
    frame_i_size: u32,
    frame_p_size: u32,
    frame_b_size: u32
});
node!(H265RateControlLayer {
    use_min_qp: u32,
    min_qp_i: i32,
    min_qp_p: i32,
    min_qp_b: i32,
    use_max_qp: u32,
    max_qp_i: i32,
    max_qp_p: i32,
    max_qp_b: i32,
    use_max_frame_size: u32,
    frame_i_size: u32,
    frame_p_size: u32,
    frame_b_size: u32
});
node!(Av1RateControlLayer {
    use_min_q_index: u32,
    min_intra: u32,
    min_predictive: u32,
    min_bipredictive: u32,
    use_max_q_index: u32,
    max_intra: u32,
    max_predictive: u32,
    max_bipredictive: u32,
    use_max_frame_size: u32,
    intra_frame_size: u32,
    predictive_frame_size: u32,
    bipredictive_frame_size: u32
});
node!(GopRemainingH264 {
    use_gop_remaining_frames: u32,
    gop_remaining_i: u32,
    gop_remaining_p: u32,
    gop_remaining_b: u32
});
node!(GopRemainingH265 {
    use_gop_remaining_frames: u32,
    gop_remaining_i: u32,
    gop_remaining_p: u32,
    gop_remaining_b: u32
});
node!(GopRemainingAv1 {
    use_gop_remaining_frames: u32,
    gop_remaining_intra: u32,
    gop_remaining_predictive: u32,
    gop_remaining_bipredictive: u32
});
node!(IntraRefreshEncodeInfo {
    intra_refresh_cycle_duration: u32,
    intra_refresh_index: u32
});
node!(QuantizationMapInfo {
    quantization_map: u64,
    width: u32,
    height: u32
});
node!(RateLimitedQuantizationMapInfo { rate_limited: u32 });
node!(DownsampledPicturesInfo { downsample_factors: u32, downsampled_input_picture_count: u32, p_downsampled_input_pictures: *const c_void, filter_class: i32, reference_source: u32, components: u32 });
node!(QueryPoolFeedbackCreateInfo {
    encode_feedback_flags: u32
});
node!(QueryPoolPerPartitionFeedbackCreateInfo {
    max_per_partition_feedback_entries: u32,
    per_partition_encode_feedback_flags: u32
});

pub struct StdMaterializer {
    blocks: Vec<Box<[u64]>>,
}

impl Default for StdMaterializer {
    fn default() -> Self {
        Self::new()
    }
}

impl StdMaterializer {
    pub fn new() -> Self {
        Self { blocks: Vec::new() }
    }

    pub fn materialize(&mut self, blob: &StdBlob) -> *const c_void {
        let bytes = blob.data.len();
        let words = bytes.div_ceil(8).max(1);
        let mut block = vec![0u64; words].into_boxed_slice();
        unsafe {
            std::ptr::copy_nonoverlapping(
                blob.data.as_ptr(),
                block.as_mut_ptr().cast::<u8>(),
                bytes,
            );
        }
        let base = block.as_mut_ptr().cast::<u8>();
        self.blocks.push(block);
        for pointer in &blob.pointers {
            let target = pointer
                .target
                .as_deref()
                .map_or(0usize, |target| self.materialize(target) as usize);
            unsafe {
                std::ptr::write_unaligned(
                    base.add(pointer.offset as usize).cast::<usize>(),
                    target,
                );
            }
        }
        base.cast()
    }

    pub fn optional(&mut self, blob: Option<&StdBlob>) -> *const c_void {
        blob.map_or(std::ptr::null(), |blob| self.materialize(blob))
    }
}

fn view_handle(scene: &Scene, id: ObjectId) -> Result<u64, Error> {
    if id.is_none() {
        Ok(0)
    } else {
        Ok(scene.view(id)?.as_raw())
    }
}

fn picture_resource_resolved(
    scene: &Scene,
    raw: &VideoPictureResource,
) -> Result<PictureResource, Error> {
    Ok(PictureResource::new(
        ST_VIDEO_PICTURE_RESOURCE,
        raw.coded_offset[0],
        raw.coded_offset[1],
        raw.coded_extent[0],
        raw.coded_extent[1],
        raw.base_array_layer,
        view_handle(scene, raw.image_view)?,
    ))
}

struct ReferenceSlots {
    slots: Vec<ReferenceSlot>,
    pictures: Vec<Option<PictureResource>>,
    chain: Chain,
    materializer: StdMaterializer,
}

impl ReferenceSlots {
    fn build(scene: &Scene, slots: &[VideoReferenceSlot]) -> Result<Self, Error> {
        let mut pictures = Vec::with_capacity(slots.len());
        for slot in slots {
            pictures.push(
                slot.picture
                    .as_ref()
                    .map(|picture| picture_resource_resolved(scene, picture))
                    .transpose()?,
            );
        }
        let mut builder = Self {
            slots: Vec::with_capacity(slots.len()),
            pictures,
            chain: Chain::new(),
            materializer: StdMaterializer::new(),
        };
        for (index, slot) in slots.iter().enumerate() {
            let picture = builder.pictures[index]
                .as_ref()
                .map_or(std::ptr::null(), |picture| {
                    (picture as *const PictureResource).cast::<c_void>()
                });
            let mut head = std::ptr::null();
            if let Some(dirty) = slot.dirty_intra_refresh_regions {
                head = builder.chain.push(
                    IntraRefreshReferenceInfo::new(ST_VIDEO_REFERENCE_INTRA_REFRESH_INFO, dirty),
                    head,
                );
            }
            if let Some(codec) = &slot.codec {
                let (s_type, pointer) = match codec {
                    VideoDpbSlot::DecodeH264(blob) => (
                        ST_VIDEO_DECODE_H264_DPB_SLOT_INFO,
                        builder.materializer.materialize(blob),
                    ),
                    VideoDpbSlot::DecodeH265(blob) => (
                        ST_VIDEO_DECODE_H265_DPB_SLOT_INFO,
                        builder.materializer.materialize(blob),
                    ),
                    VideoDpbSlot::DecodeAv1(blob) => (
                        ST_VIDEO_DECODE_AV1_DPB_SLOT_INFO,
                        builder.materializer.materialize(blob),
                    ),
                    VideoDpbSlot::EncodeH264(blob) => (
                        ST_VIDEO_ENCODE_H264_DPB_SLOT_INFO,
                        builder.materializer.materialize(blob),
                    ),
                    VideoDpbSlot::EncodeH265(blob) => (
                        ST_VIDEO_ENCODE_H265_DPB_SLOT_INFO,
                        builder.materializer.materialize(blob),
                    ),
                    VideoDpbSlot::EncodeAv1(blob) => (
                        STRUCTURE_TYPE_VIDEO_ENCODE_AV1_DPB_SLOT_INFO_KHR,
                        builder.materializer.materialize(blob),
                    ),
                };
                head = builder.chain.push(DpbSlotInfo::new(s_type, pointer), head);
            }
            let mut node = ReferenceSlot::new(ST_VIDEO_REFERENCE_SLOT, slot.slot_index, picture);
            *node.p_next_mut() = head;
            builder.slots.push(node);
        }
        Ok(builder)
    }

    fn setup(scene: &Scene, slot: Option<&VideoReferenceSlot>) -> Result<Option<Self>, Error> {
        match slot {
            Some(slot) => Ok(Some(Self::build(scene, std::slice::from_ref(slot))?)),
            None => Ok(None),
        }
    }

    fn pointer(&self) -> *const c_void {
        if self.slots.is_empty() {
            std::ptr::null()
        } else {
            self.slots.as_ptr().cast()
        }
    }

    fn count(&self) -> u32 {
        self.slots.len() as u32
    }

    fn setup_pointer(builder: &Option<Self>) -> *const c_void {
        builder
            .as_ref()
            .and_then(|builder| builder.slots.first())
            .map_or(std::ptr::null(), |slot| {
                (slot as *const ReferenceSlot).cast()
            })
    }
}

fn build_profile_extensions(
    chain: &mut Chain,
    profile: &VideoProfile,
) -> Result<*const c_void, Error> {
    let mut head = std::ptr::null();
    if let Some(rgb) = profile.rgb_conversion {
        head = chain.push(
            ProfileRgbConversion::new(ST_VIDEO_ENCODE_PROFILE_RGB_CONVERSION, u32::from(rgb)),
            head,
        );
    }
    if let Some(usage) = profile.usage {
        match usage {
            VideoProfileUsage::Decode { usage_hints } => {
                head = chain.push(DecodeUsage::new(ST_VIDEO_DECODE_USAGE, usage_hints), head);
            }
            VideoProfileUsage::Encode {
                usage_hints,
                content_hints,
                tuning_mode,
            } => {
                head = chain.push(
                    EncodeUsage::new(
                        ST_VIDEO_ENCODE_USAGE,
                        usage_hints,
                        content_hints,
                        tuning_mode as i32,
                    ),
                    head,
                );
            }
        }
    }
    head = match &profile.codec {
        VideoCodecProfile::DecodeH264 {
            profile_idc,
            picture_layout,
        } => chain.push(
            DecodeH264Profile::new(
                ST_VIDEO_DECODE_H264_PROFILE_INFO,
                *profile_idc as i32,
                *picture_layout,
            ),
            head,
        ),
        VideoCodecProfile::DecodeH265 { profile_idc } => chain.push(
            DecodeH265Profile::new(ST_VIDEO_DECODE_H265_PROFILE_INFO, *profile_idc as i32),
            head,
        ),
        VideoCodecProfile::DecodeAv1 {
            profile,
            film_grain_support,
        } => chain.push(
            DecodeAv1Profile::new(
                ST_VIDEO_DECODE_AV1_PROFILE_INFO,
                *profile as i32,
                u32::from(*film_grain_support),
            ),
            head,
        ),
        VideoCodecProfile::DecodeVp9 { profile } => chain.push(
            DecodeVp9Profile::new(ST_VIDEO_DECODE_VP9_PROFILE_INFO, *profile as i32),
            head,
        ),
        VideoCodecProfile::EncodeH264 { profile_idc } => chain.push(
            EncodeH264Profile::new(ST_VIDEO_ENCODE_H264_PROFILE_INFO, *profile_idc as i32),
            head,
        ),
        VideoCodecProfile::EncodeH265 { profile_idc } => chain.push(
            EncodeH265Profile::new(ST_VIDEO_ENCODE_H265_PROFILE_INFO, *profile_idc as i32),
            head,
        ),
        VideoCodecProfile::EncodeAv1 { profile } => chain.push(
            EncodeAv1Profile::new(
                STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PROFILE_INFO_KHR,
                *profile as i32,
            ),
            head,
        ),
    };
    Ok(head)
}

fn profile_info(profile: &VideoProfile, head: *const c_void) -> ProfileInfo {
    let mut root = ProfileInfo::new(
        ST_VIDEO_PROFILE_INFO,
        profile.codec_operation,
        profile.chroma_subsampling,
        profile.luma_bit_depth,
        profile.chroma_bit_depth,
    );
    root.p_next = head;
    root
}

fn build_profile(chain: &mut Chain, profile: &VideoProfile) -> Result<*const c_void, Error> {
    let head = build_profile_extensions(chain, profile)?;
    let root = profile_info(profile, head);
    Ok(chain.push(root, head))
}

#[repr(C)]
struct VideoProfileListNode {
    s_type: i32,
    p_next: *const c_void,
    profile_count: u32,
    p_profiles: *const c_void,
}

pub struct VideoProfileList {
    _chain: Chain,
    _profiles: Box<[ProfileInfo]>,
    node: Box<VideoProfileListNode>,
}

impl VideoProfileList {
    pub fn build(profiles: &[VideoProfile]) -> Result<Self, Error> {
        let mut chain = Chain::new();
        let mut nodes = Vec::with_capacity(profiles.len());
        for profile in profiles {
            let head = build_profile_extensions(&mut chain, profile)?;
            nodes.push(profile_info(profile, head));
        }
        let nodes = nodes.into_boxed_slice();
        let node = Box::new(VideoProfileListNode {
            s_type: ST_VIDEO_PROFILE_LIST_INFO,
            p_next: std::ptr::null(),
            profile_count: u32::try_from(nodes.len()).map_err(|_| {
                Error::UnsupportedCapture("video profile list exceeds u32 count".to_owned())
            })?,
            p_profiles: if nodes.is_empty() {
                std::ptr::null()
            } else {
                nodes.as_ptr().cast()
            },
        });
        Ok(Self {
            _chain: chain,
            _profiles: nodes,
            node,
        })
    }

    pub fn attach(&mut self, existing: *const c_void) -> *const c_void {
        self.node.p_next = existing;
        (&*self.node as *const VideoProfileListNode).cast()
    }
}

pub fn create_encode_feedback_query_pool(
    context: &Context,
    pool: &QueryPool,
) -> Result<vk::QueryPool, Error> {
    let profile = pool.video_profile.as_ref().ok_or_else(|| {
        Error::UnsupportedCapture(
            "video encode feedback query pool carries no video profile".to_owned(),
        )
    })?;
    let flags = pool.video_encode_feedback.ok_or_else(|| {
        Error::UnsupportedCapture(
            "video encode feedback query pool carries no feedback flags".to_owned(),
        )
    })?;
    let mut chain = Chain::new();
    let profile_pointer = build_profile(&mut chain, profile)?;
    let feedback_pointer = chain.push(
        QueryPoolFeedbackCreateInfo::new(ST_QUERY_POOL_VIDEO_ENCODE_FEEDBACK_CREATE_INFO, flags),
        profile_pointer,
    );
    let feedback_pointer =
        if let Some((entries, per_partition_flags)) = pool.video_encode_per_partition_feedback {
            chain.push(
                QueryPoolPerPartitionFeedbackCreateInfo::new(
                    ST_QUERY_POOL_VIDEO_ENCODE_PER_PARTITION_FEEDBACK_CREATE_INFO,
                    entries,
                    per_partition_flags,
                ),
                feedback_pointer,
            )
        } else {
            feedback_pointer
        };
    let mut info = vk::QueryPoolCreateInfo::default()
        .query_type(vk::QueryType::from_raw(pool.query_type as i32))
        .query_count(pool.count)
        .pipeline_statistics(vk::QueryPipelineStatisticFlags::from_raw(pool.statistics));
    info.p_next = feedback_pointer;
    let handle = unsafe { context.device.create_query_pool(&info, None) }.map_err(|source| {
        Error::Vulkan {
            call: "vkCreateQueryPool",
            source,
        }
    })?;
    Ok(handle)
}

pub fn create_session(
    context: &Context,
    session: &VideoSession,
) -> Result<(vk::VideoSessionKHR, Vec<vk::DeviceMemory>), Error> {
    let create = context
        .optional
        .create_video_session_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let query = context
        .optional
        .get_video_session_memory_requirements_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let bind = context
        .optional
        .bind_video_session_memory_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let mut chain = Chain::new();
    let profile = build_profile(&mut chain, &session.profile)?;
    let header_pointer = match &session.std_header {
        Some(header) => {
            let mut properties = ExtensionProperties {
                extension_name: [0; 256],
                spec_version: header.spec_version,
            };
            let bytes = header.name.as_bytes();
            let length = bytes.len().min(255);
            properties.extension_name[..length].copy_from_slice(&bytes[..length]);
            chain.push_plain(properties)
        }
        None => std::ptr::null(),
    };
    let mut head = std::ptr::null();
    if let Some(factors) = session.downsample_factors {
        head = chain.push(
            DownsampledSessionCreate::new(
                STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_SESSION_CREATE_INFO_NV,
                factors,
            ),
            head,
        );
    }
    if let Some(rgb) = session.rgb_conversion {
        head = chain.push(
            SessionRgbConversion::new(
                ST_VIDEO_ENCODE_SESSION_RGB_CONVERSION_CREATE,
                rgb.model,
                rgb.range,
                rgb.x_chroma_offset,
                rgb.y_chroma_offset,
            ),
            head,
        );
    }
    if let Some(mode) = session.intra_refresh_mode {
        head = chain.push(
            IntraRefreshSessionCreate::new(
                ST_VIDEO_ENCODE_SESSION_INTRA_REFRESH_CREATE,
                mode as i32,
            ),
            head,
        );
    }
    if let Some(level) = session.encode_av1 {
        head = chain.push(
            EncodeAv1SessionCreate::new(
                STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_CREATE_INFO_KHR,
                u32::from(level.use_max_level),
                level.max_level as i32,
            ),
            head,
        );
    }
    if let Some(level) = session.encode_h265 {
        head = chain.push(
            EncodeH265SessionCreate::new(
                ST_VIDEO_ENCODE_H265_SESSION_CREATE,
                u32::from(level.use_max_level),
                level.max_level as i32,
            ),
            head,
        );
    }
    if let Some(level) = session.encode_h264 {
        head = chain.push(
            EncodeH264SessionCreate::new(
                ST_VIDEO_ENCODE_H264_SESSION_CREATE,
                u32::from(level.use_max_level),
                level.max_level as i32,
            ),
            head,
        );
    }
    let info = SessionCreate::new(
        ST_VIDEO_SESSION_CREATE,
        session.queue_family_index,
        session.flags,
        profile,
        session.picture_format as i32,
        session.max_coded_extent[0],
        session.max_coded_extent[1],
        session.reference_picture_format as i32,
        session.max_dpb_slots,
        session.max_active_reference_pictures,
        header_pointer,
    );
    let info_pointer = chain.push(info, head);
    let mut handle = vk::VideoSessionKHR::null();
    let result = unsafe {
        create(
            context.device.handle(),
            info_pointer,
            std::ptr::null(),
            &mut handle,
        )
    };
    check_vk("vkCreateVideoSessionKHR", result)?;
    let mut count = 0u32;
    let result = unsafe {
        query(
            context.device.handle(),
            handle,
            &mut count,
            std::ptr::null_mut(),
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(Error::Vulkan {
            call: "vkGetVideoSessionMemoryRequirementsKHR",
            source: result,
        });
    }
    let mut requirements = vec![vk::VideoSessionMemoryRequirementsKHR::default(); count as usize];
    if count > 0 {
        let result = unsafe {
            query(
                context.device.handle(),
                handle,
                &mut count,
                requirements.as_mut_ptr().cast(),
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkGetVideoSessionMemoryRequirementsKHR",
                source: result,
            });
        }
    }
    let mut memories = Vec::with_capacity(requirements.len());
    let mut bindings = Vec::with_capacity(requirements.len());
    for requirement in requirements.iter().take(count as usize) {
        let memory_type = context
            .find_memory_type(
                requirement.memory_requirements.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .ok_or(Error::MemoryType)?;
        let memory = context.allocate_memory(
            requirement.memory_requirements.size.max(1),
            memory_type,
            None,
            false,
        )?;
        memories.push(memory);
        bindings.push(
            vk::BindVideoSessionMemoryInfoKHR::default()
                .memory_bind_index(requirement.memory_bind_index)
                .memory(memory)
                .memory_offset(0)
                .memory_size(requirement.memory_requirements.size),
        );
    }
    if !bindings.is_empty() {
        let result = unsafe {
            bind(
                context.device.handle(),
                handle,
                bindings.len() as u32,
                bindings.as_ptr().cast(),
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkBindVideoSessionMemoryKHR",
                source: result,
            });
        }
    }
    Ok((handle, memories))
}

fn build_h264_add(
    chain: &mut Chain,
    materializer: &mut StdMaterializer,
    add: &VideoH264ParametersAdd,
    s_type: i32,
    head: *const c_void,
) -> *const c_void {
    let sps = materializer.optional(add.sps.as_ref());
    let pps = materializer.optional(add.pps.as_ref());
    let sps_count = add.sps.as_ref().map_or(0, |blob| blob.count);
    let pps_count = add.pps.as_ref().map_or(0, |blob| blob.count);
    chain.push(
        H264ParametersAdd::new(s_type, sps_count, sps, pps_count, pps),
        head,
    )
}

fn build_h265_add(
    chain: &mut Chain,
    materializer: &mut StdMaterializer,
    add: &VideoH265ParametersAdd,
    s_type: i32,
    head: *const c_void,
) -> *const c_void {
    let vps = materializer.optional(add.vps.as_ref());
    let sps = materializer.optional(add.sps.as_ref());
    let pps = materializer.optional(add.pps.as_ref());
    let vps_count = add.vps.as_ref().map_or(0, |blob| blob.count);
    let sps_count = add.sps.as_ref().map_or(0, |blob| blob.count);
    let pps_count = add.pps.as_ref().map_or(0, |blob| blob.count);
    chain.push(
        H265ParametersAdd::new(s_type, vps_count, vps, sps_count, sps, pps_count, pps),
        head,
    )
}

fn build_h264_create(
    chain: &mut Chain,
    materializer: &mut StdMaterializer,
    create: &VideoH264ParametersCreate,
    s_type: i32,
    add_s_type: i32,
    head: *const c_void,
) -> *const c_void {
    let add = if create.add.is_empty() {
        std::ptr::null()
    } else {
        build_h264_add(
            chain,
            materializer,
            &create.add,
            add_s_type,
            std::ptr::null(),
        )
    };
    chain.push(
        H264ParametersCreate::new(s_type, create.max_sps_count, create.max_pps_count, add),
        head,
    )
}

fn build_h265_create(
    chain: &mut Chain,
    materializer: &mut StdMaterializer,
    create: &VideoH265ParametersCreate,
    s_type: i32,
    add_s_type: i32,
    head: *const c_void,
) -> *const c_void {
    let add = if create.add.is_empty() {
        std::ptr::null()
    } else {
        build_h265_add(
            chain,
            materializer,
            &create.add,
            add_s_type,
            std::ptr::null(),
        )
    };
    chain.push(
        H265ParametersCreate::new(
            s_type,
            create.max_vps_count,
            create.max_sps_count,
            create.max_pps_count,
            add,
        ),
        head,
    )
}

pub fn create_session_parameters(
    context: &Context,
    scene: &Scene,
    parameters: &VideoSessionParameters,
) -> Result<vk::VideoSessionParametersKHR, Error> {
    let create = context
        .optional
        .create_video_session_parameters_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let session = scene.video_session(parameters.session)?;
    let template = match parameters.template {
        Some(template) => scene.video_session_parameters(template)?.as_raw(),
        None => 0,
    };
    let mut chain = Chain::new();
    let mut materializer = StdMaterializer::new();
    let mut head = std::ptr::null();
    if let Some(params) = &parameters.decode_av1 {
        let sequence = materializer.optional(params.sequence_header.as_ref());
        head = chain.push(
            Av1DecodeParametersCreate::new(ST_VIDEO_DECODE_AV1_SESSION_PARAMETERS_CREATE, sequence),
            head,
        );
    }
    if let Some(params) = &parameters.encode_h264 {
        head = build_h264_create(
            &mut chain,
            &mut materializer,
            params,
            ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_CREATE,
            ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    if let Some(params) = &parameters.encode_h265 {
        head = build_h265_create(
            &mut chain,
            &mut materializer,
            params,
            ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_CREATE,
            ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    if let Some(params) = &parameters.decode_h264 {
        head = build_h264_create(
            &mut chain,
            &mut materializer,
            params,
            ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_CREATE,
            ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    if let Some(params) = &parameters.decode_h265 {
        head = build_h265_create(
            &mut chain,
            &mut materializer,
            params,
            ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_CREATE,
            ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    if let Some(params) = &parameters.encode_av1 {
        let sequence = materializer.optional(params.sequence_header.as_ref());
        let model = materializer.optional(params.decoder_model.as_ref());
        let points = materializer.optional(params.operating_points.as_ref());
        let count = params
            .operating_points
            .as_ref()
            .map_or(0, |blob| blob.count);
        head = chain.push(
            Av1EncodeParametersCreate::new(
                STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_PARAMETERS_CREATE_INFO_KHR,
                sequence,
                model,
                count,
                points,
            ),
            head,
        );
    }
    if let Some(quality_level) = parameters.quality_level {
        head = chain.push(
            QualityLevelInfo::new(ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO, quality_level),
            head,
        );
    }
    if let Some(extent) = parameters.quantization_map_texel_size {
        head = chain.push(
            QuantizationMapSessionParametersCreate::new(
                ST_VIDEO_ENCODE_QUANTIZATION_MAP_SESSION_PARAMETERS_CREATE,
                extent[0],
                extent[1],
            ),
            head,
        );
    }
    let info = SessionParametersCreate::new(
        ST_VIDEO_SESSION_PARAMETERS_CREATE,
        parameters.flags,
        template,
        session.as_raw(),
    );
    let info_pointer = chain.push(info, head);
    let mut handle = vk::VideoSessionParametersKHR::null();
    let result = unsafe {
        create(
            context.device.handle(),
            info_pointer,
            std::ptr::null(),
            &mut handle,
        )
    };
    check_vk("vkCreateVideoSessionParametersKHR", result)?;
    Ok(handle)
}

pub fn update_session_parameters(
    context: &Context,
    scene: &Scene,
    parameters: ObjectId,
    update: &VideoSessionParametersUpdate,
) -> Result<(), Error> {
    let call = context
        .optional
        .update_video_session_parameters_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let handle = scene.video_session_parameters(parameters)?;
    let mut chain = Chain::new();
    let mut materializer = StdMaterializer::new();
    let mut head = std::ptr::null();
    if let Some(add) = &update.encode_h265 {
        head = build_h265_add(
            &mut chain,
            &mut materializer,
            add,
            ST_VIDEO_ENCODE_H265_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    if let Some(add) = &update.encode_h264 {
        head = build_h264_add(
            &mut chain,
            &mut materializer,
            add,
            ST_VIDEO_ENCODE_H264_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    if let Some(add) = &update.decode_h265 {
        head = build_h265_add(
            &mut chain,
            &mut materializer,
            add,
            ST_VIDEO_DECODE_H265_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    if let Some(add) = &update.decode_h264 {
        head = build_h264_add(
            &mut chain,
            &mut materializer,
            add,
            ST_VIDEO_DECODE_H264_SESSION_PARAMETERS_ADD,
            head,
        );
    }
    let info = SessionParametersUpdate::new(
        ST_VIDEO_SESSION_PARAMETERS_UPDATE,
        update.update_sequence_count,
    );
    let info_pointer = chain.push(info, head);
    let result = unsafe { call(context.device.handle(), handle, info_pointer) };
    check_vk("vkUpdateVideoSessionParametersKHR", result)
}

fn bounds_fields(
    bounds: VideoRateControlLayerBounds,
) -> (u32, i32, i32, i32, u32, i32, i32, i32, u32, u32, u32, u32) {
    (
        u32::from(bounds.use_min),
        bounds.min_i,
        bounds.min_p,
        bounds.min_b,
        u32::from(bounds.use_max),
        bounds.max_i,
        bounds.max_p,
        bounds.max_b,
        u32::from(bounds.use_max_frame_size),
        bounds.frame_i,
        bounds.frame_p,
        bounds.frame_b,
    )
}

fn build_rate_control(
    chain: &mut Chain,
    layers: &mut Vec<RateControlLayerInfo>,
    state: &VideoRateControlState,
    head: *const c_void,
) -> *const c_void {
    let mut head = head;
    if let Some(rate_control) = &state.rate_control {
        layers.clear();
        for layer in &rate_control.layers {
            let mut node = RateControlLayerInfo::new(
                ST_VIDEO_ENCODE_RATE_CONTROL_LAYER,
                layer.average_bitrate,
                layer.max_bitrate,
                layer.frame_rate_numerator,
                layer.frame_rate_denominator,
            );
            if let Some(codec) = layer.codec {
                let pointer = match codec {
                    VideoRateControlLayerCodec::H264(bounds) => {
                        let (
                            use_min,
                            min_i,
                            min_p,
                            min_b,
                            use_max,
                            max_i,
                            max_p,
                            max_b,
                            use_frame,
                            frame_i,
                            frame_p,
                            frame_b,
                        ) = bounds_fields(bounds);
                        chain.push(
                            H264RateControlLayer::new(
                                ST_VIDEO_ENCODE_H264_RATE_CONTROL_LAYER_INFO,
                                use_min,
                                min_i,
                                min_p,
                                min_b,
                                use_max,
                                max_i,
                                max_p,
                                max_b,
                                use_frame,
                                frame_i,
                                frame_p,
                                frame_b,
                            ),
                            std::ptr::null(),
                        )
                    }
                    VideoRateControlLayerCodec::H265(bounds) => {
                        let (
                            use_min,
                            min_i,
                            min_p,
                            min_b,
                            use_max,
                            max_i,
                            max_p,
                            max_b,
                            use_frame,
                            frame_i,
                            frame_p,
                            frame_b,
                        ) = bounds_fields(bounds);
                        chain.push(
                            H265RateControlLayer::new(
                                ST_VIDEO_ENCODE_H265_RATE_CONTROL_LAYER_INFO,
                                use_min,
                                min_i,
                                min_p,
                                min_b,
                                use_max,
                                max_i,
                                max_p,
                                max_b,
                                use_frame,
                                frame_i,
                                frame_p,
                                frame_b,
                            ),
                            std::ptr::null(),
                        )
                    }
                    VideoRateControlLayerCodec::Av1(bounds) => {
                        let (
                            use_min,
                            min_i,
                            min_p,
                            min_b,
                            use_max,
                            max_i,
                            max_p,
                            max_b,
                            use_frame,
                            frame_i,
                            frame_p,
                            frame_b,
                        ) = bounds_fields(bounds);
                        chain.push(
                            Av1RateControlLayer::new(
                                STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_LAYER_INFO_KHR,
                                use_min,
                                min_i as u32,
                                min_p as u32,
                                min_b as u32,
                                use_max,
                                max_i as u32,
                                max_p as u32,
                                max_b as u32,
                                use_frame,
                                frame_i,
                                frame_p,
                                frame_b,
                            ),
                            std::ptr::null(),
                        )
                    }
                };
                *node.p_next_mut() = pointer;
            }
            layers.push(node);
        }
        let pointer = if layers.is_empty() {
            std::ptr::null()
        } else {
            layers.as_ptr().cast()
        };
        head = chain.push(
            RateControlInfo::new(
                ST_VIDEO_ENCODE_RATE_CONTROL,
                rate_control.flags,
                rate_control.rate_control_mode,
                layers.len() as u32,
                pointer,
                rate_control.virtual_buffer_size_in_ms,
                rate_control.initial_virtual_buffer_size_in_ms,
            ),
            head,
        );
    }
    if let Some(rate_control) = &state.h264 {
        head = chain.push(
            RateControl::new(
                ST_VIDEO_ENCODE_H264_RATE_CONTROL_INFO,
                rate_control.flags,
                rate_control.gop_frame_count,
                rate_control.period,
                rate_control.consecutive_b_frame_count,
                rate_control.temporal_layer_count,
            ),
            head,
        );
    }
    if let Some(rate_control) = &state.h265 {
        head = chain.push(
            RateControl::new(
                ST_VIDEO_ENCODE_H265_RATE_CONTROL_INFO,
                rate_control.flags,
                rate_control.gop_frame_count,
                rate_control.period,
                rate_control.consecutive_b_frame_count,
                rate_control.temporal_layer_count,
            ),
            head,
        );
    }
    if let Some(rate_control) = &state.av1 {
        head = chain.push(
            RateControl::new(
                STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_INFO_KHR,
                rate_control.flags,
                rate_control.gop_frame_count,
                rate_control.period,
                rate_control.consecutive_b_frame_count,
                rate_control.temporal_layer_count,
            ),
            head,
        );
    }
    head
}

fn add_inline_query(
    chain: &mut Chain,
    scene: &Scene,
    query: Option<VideoInlineQuery>,
    head: *const c_void,
) -> Result<*const c_void, Error> {
    let Some(query) = query else {
        return Ok(head);
    };
    let pool = if query.query_pool.is_none() {
        0
    } else {
        scene
            .query_pool(query.query_pool)?
            .ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "video inline query used query pool #{} which replay skipped",
                    query.query_pool.raw()
                ))
            })?
            .as_raw()
    };
    Ok(chain.push(
        InlineQueryInfo::new(
            ST_VIDEO_INLINE_QUERY_INFO,
            pool,
            query.first_query,
            query.query_count,
        ),
        head,
    ))
}

pub fn begin(
    context: &Context,
    scene: &Scene,
    command_buffer: vk::CommandBuffer,
    info: &VideoBeginCoding,
) -> Result<(), Error> {
    let call = context
        .optional
        .cmd_begin_video_coding_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let mut chain = Chain::new();
    let mut layers = Vec::new();
    let mut head = build_rate_control(
        &mut chain,
        &mut layers,
        &info.rate_control,
        std::ptr::null(),
    );
    if let Some(remaining) = info.gop_remaining {
        head = match remaining {
            VideoGopRemaining::H264 {
                use_remaining,
                i,
                p,
                b,
            } => chain.push(
                GopRemainingH264::new(
                    ST_VIDEO_ENCODE_H264_GOP_REMAINING,
                    u32::from(use_remaining),
                    i,
                    p,
                    b,
                ),
                head,
            ),
            VideoGopRemaining::H265 {
                use_remaining,
                i,
                p,
                b,
            } => chain.push(
                GopRemainingH265::new(
                    ST_VIDEO_ENCODE_H265_GOP_REMAINING,
                    u32::from(use_remaining),
                    i,
                    p,
                    b,
                ),
                head,
            ),
            VideoGopRemaining::Av1 {
                use_remaining,
                intra,
                predictive,
                bipredictive,
            } => chain.push(
                GopRemainingAv1::new(
                    STRUCTURE_TYPE_VIDEO_ENCODE_AV1_GOP_REMAINING_FRAME_INFO_KHR,
                    u32::from(use_remaining),
                    intra,
                    predictive,
                    bipredictive,
                ),
                head,
            ),
        };
    }
    let references = ReferenceSlots::build(scene, &info.reference_slots)?;
    let session = scene.video_session(info.session)?;
    let parameters = match info.parameters {
        Some(parameters) => scene.video_session_parameters(parameters)?.as_raw(),
        None => 0,
    };
    let mut root = BeginCodingInfo::new(
        ST_VIDEO_BEGIN_CODING,
        info.flags,
        session.as_raw(),
        parameters,
        references.count(),
        references.pointer(),
    );
    *root.p_next_mut() = head;
    unsafe { call(command_buffer, (&root as *const BeginCodingInfo).cast()) };
    Ok(())
}

pub fn control(
    context: &Context,
    command_buffer: vk::CommandBuffer,
    info: &VideoCodingControl,
) -> Result<(), Error> {
    let call = context
        .optional
        .cmd_control_video_coding_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let mut chain = Chain::new();
    let mut layers = Vec::new();
    let mut head = build_rate_control(
        &mut chain,
        &mut layers,
        &info.rate_control,
        std::ptr::null(),
    );
    if let Some(quality_level) = info.quality_level {
        head = chain.push(
            QualityLevelInfo::new(ST_VIDEO_ENCODE_QUALITY_LEVEL_INFO, quality_level),
            head,
        );
    }
    let mut root = ControlCodingInfo::new(ST_VIDEO_CODING_CONTROL, info.flags);
    *root.p_next_mut() = head;
    unsafe { call(command_buffer, (&root as *const ControlCodingInfo).cast()) };
    Ok(())
}

fn decode_picture_chain(
    chain: &mut Chain,
    materializer: &mut StdMaterializer,
    picture: &VideoDecodePicture,
    head: *const c_void,
) -> *const c_void {
    match picture {
        VideoDecodePicture::H264(picture) => {
            let std_picture = materializer.materialize(&picture.std_picture);
            let offsets = if picture.slice_offsets.is_empty() {
                std::ptr::null()
            } else {
                picture.slice_offsets.as_ptr()
            };
            chain.push(
                DecodeH264PictureInfo::new(
                    ST_VIDEO_DECODE_H264_PICTURE_INFO,
                    std_picture,
                    picture.slice_offsets.len() as u32,
                    offsets,
                ),
                head,
            )
        }
        VideoDecodePicture::H265(picture) => {
            let std_picture = materializer.materialize(&picture.std_picture);
            let offsets = if picture.slice_segment_offsets.is_empty() {
                std::ptr::null()
            } else {
                picture.slice_segment_offsets.as_ptr()
            };
            chain.push(
                DecodeH265PictureInfo::new(
                    ST_VIDEO_DECODE_H265_PICTURE_INFO,
                    std_picture,
                    picture.slice_segment_offsets.len() as u32,
                    offsets,
                ),
                head,
            )
        }
        VideoDecodePicture::Av1(picture) => {
            let std_picture = materializer.materialize(&picture.std_picture);
            let (offsets, sizes) = if picture.tile_offsets.is_empty() {
                (std::ptr::null(), std::ptr::null())
            } else {
                (picture.tile_offsets.as_ptr(), picture.tile_sizes.as_ptr())
            };
            chain.push(
                DecodeAv1PictureInfo::new(
                    ST_VIDEO_DECODE_AV1_PICTURE_INFO,
                    std_picture,
                    picture.reference_name_slot_indices,
                    picture.frame_header_offset,
                    picture.tile_offsets.len() as u32,
                    offsets,
                    sizes,
                ),
                head,
            )
        }
        VideoDecodePicture::Vp9(picture) => {
            let std_picture = materializer.materialize(&picture.std_picture);
            chain.push(
                DecodeVp9PictureInfo::new(
                    ST_VIDEO_DECODE_VP9_PICTURE_INFO,
                    std_picture,
                    picture.reference_name_slot_indices,
                    picture.uncompressed_header_offset,
                    picture.compressed_header_offset,
                    picture.tiles_offset,
                ),
                head,
            )
        }
    }
}

pub fn decode(
    context: &Context,
    scene: &Scene,
    command_buffer: vk::CommandBuffer,
    info: &VideoDecode,
) -> Result<(), Error> {
    let call = context
        .optional
        .cmd_decode_video_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_decode_queue"))?;
    let mut chain = Chain::new();
    let mut materializer = StdMaterializer::new();
    let mut head = decode_picture_chain(
        &mut chain,
        &mut materializer,
        &info.picture,
        std::ptr::null(),
    );
    head = add_inline_query(&mut chain, scene, info.inline_query, head)?;
    if let Some(parameters) = &info.inline_parameters {
        head = match parameters {
            VideoInlineSessionParameters::H264 { sps, pps } => chain.push(
                DecodeH264InlineParameters::new(
                    ST_VIDEO_DECODE_H264_INLINE_SESSION_PARAMETERS_INFO,
                    materializer.optional(sps.as_ref()),
                    materializer.optional(pps.as_ref()),
                ),
                head,
            ),
            VideoInlineSessionParameters::H265 { vps, sps, pps } => chain.push(
                DecodeH265InlineParameters::new(
                    ST_VIDEO_DECODE_H265_INLINE_SESSION_PARAMETERS_INFO,
                    materializer.optional(vps.as_ref()),
                    materializer.optional(sps.as_ref()),
                    materializer.optional(pps.as_ref()),
                ),
                head,
            ),
            VideoInlineSessionParameters::Av1 { sequence_header } => chain.push(
                DecodeAv1InlineParameters::new(
                    ST_VIDEO_DECODE_AV1_INLINE_SESSION_PARAMETERS_INFO,
                    materializer.optional(sequence_header.as_ref()),
                ),
                head,
            ),
        };
    }
    let setup = ReferenceSlots::setup(scene, info.setup_reference_slot.as_ref())?;
    let references = ReferenceSlots::build(scene, &info.reference_slots)?;
    let dst = picture_resource_resolved(scene, &info.dst_picture)?;
    let src_buffer = if info.src_buffer.is_none() {
        0
    } else {
        scene.buffer(info.src_buffer)?.as_raw()
    };
    let mut root = DecodeInfo::new(
        ST_VIDEO_DECODE_INFO,
        info.flags,
        src_buffer,
        info.src_buffer_offset,
        info.src_buffer_range,
        dst,
        ReferenceSlots::setup_pointer(&setup),
        references.count(),
        references.pointer(),
    );
    *root.p_next_mut() = head;
    unsafe { call(command_buffer, (&root as *const DecodeInfo).cast()) };
    Ok(())
}

fn encode_picture_chain(
    chain: &mut Chain,
    materializer: &mut StdMaterializer,
    picture: &VideoEncodePicture,
    entries_h264: &mut Vec<EncodeH264NaluSliceInfo>,
    entries_h265: &mut Vec<EncodeH265NaluSliceInfo>,
    head: *const c_void,
) -> *const c_void {
    match picture {
        VideoEncodePicture::H264(picture) => {
            let std_picture = materializer.materialize(&picture.std_picture);
            entries_h264.clear();
            for slice in &picture.slices {
                entries_h264.push(EncodeH264NaluSliceInfo::new(
                    ST_VIDEO_ENCODE_H264_NALU_SLICE_INFO,
                    slice.constant_qp,
                    materializer.materialize(&slice.slice_header),
                ));
            }
            let pointer = if entries_h264.is_empty() {
                std::ptr::null()
            } else {
                entries_h264.as_ptr().cast()
            };
            chain.push(
                EncodeH264PictureInfo::new(
                    ST_VIDEO_ENCODE_H264_PICTURE_INFO,
                    entries_h264.len() as u32,
                    pointer,
                    std_picture,
                    u32::from(picture.generate_prefix_nalu),
                ),
                head,
            )
        }
        VideoEncodePicture::H265(picture) => {
            let std_picture = materializer.materialize(&picture.std_picture);
            entries_h265.clear();
            for slice in &picture.slices {
                entries_h265.push(EncodeH265NaluSliceInfo::new(
                    ST_VIDEO_ENCODE_H265_NALU_SLICE_SEGMENT_INFO,
                    slice.constant_qp,
                    materializer.materialize(&slice.slice_header),
                ));
            }
            let pointer = if entries_h265.is_empty() {
                std::ptr::null()
            } else {
                entries_h265.as_ptr().cast()
            };
            chain.push(
                EncodeH265PictureInfo::new(
                    ST_VIDEO_ENCODE_H265_PICTURE_INFO,
                    entries_h265.len() as u32,
                    pointer,
                    std_picture,
                ),
                head,
            )
        }
        VideoEncodePicture::Av1(picture) => {
            let std_picture = materializer.materialize(&picture.std_picture);
            chain.push(
                EncodeAv1PictureInfo::new(
                    STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PICTURE_INFO_KHR,
                    picture.prediction_mode as i32,
                    picture.rate_control_group as i32,
                    picture.constant_q_index,
                    std_picture,
                    picture.reference_name_slot_indices,
                    u32::from(picture.primary_reference_cdf_only),
                    u32::from(picture.generate_obu_extension_header),
                ),
                head,
            )
        }
    }
}

pub fn encode(
    context: &Context,
    scene: &Scene,
    command_buffer: vk::CommandBuffer,
    info: &VideoEncode,
) -> Result<(), Error> {
    let call = context
        .optional
        .cmd_encode_video_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_encode_queue"))?;
    let mut chain = Chain::new();
    let mut materializer = StdMaterializer::new();
    let mut entries_h264 = Vec::new();
    let mut entries_h265 = Vec::new();
    let mut downsampled_pictures = Vec::new();
    let mut head = encode_picture_chain(
        &mut chain,
        &mut materializer,
        &info.picture,
        &mut entries_h264,
        &mut entries_h265,
        std::ptr::null(),
    );
    head = add_inline_query(&mut chain, scene, info.inline_query, head)?;
    if let Some(values) = info.intra_refresh {
        head = chain.push(
            IntraRefreshEncodeInfo::new(ST_VIDEO_ENCODE_INTRA_REFRESH_INFO, values[0], values[1]),
            head,
        );
    }
    if let Some(map) = &info.quantization_map {
        head = chain.push(
            QuantizationMapInfo::new(
                ST_VIDEO_ENCODE_QUANTIZATION_MAP_INFO,
                view_handle(scene, map.view)?,
                map.extent[0],
                map.extent[1],
            ),
            head,
        );
    }
    if let Some(rate_limited) = info.rate_limited_quantization_map {
        head = chain.push(
            RateLimitedQuantizationMapInfo::new(
                STRUCTURE_TYPE_VIDEO_ENCODE_RATE_LIMITED_QUANTIZATION_MAP_INFO_NV,
                u32::from(rate_limited),
            ),
            head,
        );
    }
    if let Some(downsampled) = &info.downsampled {
        downsampled_pictures.clear();
        for picture in &downsampled.pictures {
            downsampled_pictures.push(picture_resource_resolved(scene, picture)?);
        }
        let pointer = if downsampled_pictures.is_empty() {
            std::ptr::null()
        } else {
            downsampled_pictures.as_ptr().cast()
        };
        head = chain.push(
            DownsampledPicturesInfo::new(
                STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_INFO_NV,
                downsampled.downsample_factors,
                downsampled_pictures.len() as u32,
                pointer,
                downsampled.filter_class as i32,
                downsampled.reference_source,
                downsampled.components,
            ),
            head,
        );
    }
    let setup = ReferenceSlots::setup(scene, info.setup_reference_slot.as_ref())?;
    let references = ReferenceSlots::build(scene, &info.reference_slots)?;
    let src = picture_resource_resolved(scene, &info.src_picture)?;
    let dst_buffer = if info.dst_buffer.is_none() {
        0
    } else {
        scene.buffer(info.dst_buffer)?.as_raw()
    };
    let mut root = EncodeInfo::new(
        ST_VIDEO_ENCODE_INFO,
        info.flags,
        dst_buffer,
        info.dst_buffer_offset,
        info.dst_buffer_range,
        src,
        ReferenceSlots::setup_pointer(&setup),
        references.count(),
        references.pointer(),
        info.preceding_externally_encoded_bytes,
    );
    *root.p_next_mut() = head;
    unsafe { call(command_buffer, (&root as *const EncodeInfo).cast()) };
    Ok(())
}

pub fn end(context: &Context, command_buffer: vk::CommandBuffer, flags: u32) -> Result<(), Error> {
    let call = context
        .optional
        .cmd_end_video_coding_khr
        .ok_or(Error::MissingExtension("VK_KHR_video_queue"))?;
    let root = EndCodingInfo::new(ST_VIDEO_END_CODING, flags);
    unsafe { call(command_buffer, (&root as *const EndCodingInfo).cast()) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::video::{StdBlob, StdPointer};

    #[test]
    fn std_materializer_patches_nested_pointer_graph() {
        let child_data = 0x1122_3344_5566_7788u64.to_le_bytes().to_vec();
        let child = StdBlob {
            stride: 8,
            count: 1,
            data: child_data.clone(),
            pointers: Vec::new(),
        };
        let root = StdBlob {
            stride: 16,
            count: 1,
            data: vec![0xff; 16],
            pointers: vec![
                StdPointer {
                    offset: 0,
                    target: None,
                },
                StdPointer {
                    offset: 8,
                    target: Some(Box::new(child)),
                },
            ],
        };
        let mut materializer = StdMaterializer::new();
        assert!(materializer.optional(None).is_null());
        let pointer = materializer.materialize(&root);
        assert!(!pointer.is_null());
        let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), 16) };
        assert_eq!(&bytes[..8], &[0; 8]);
        let child_pointer =
            usize::from_le_bytes(bytes[8..16].try_into().expect("pointer bytes")) as *const u8;
        assert!(!child_pointer.is_null());
        let materialized_child = unsafe { std::slice::from_raw_parts(child_pointer, 8) };
        assert_eq!(materialized_child, child_data.as_slice());
        let second = materializer.optional(Some(&root));
        assert!(!second.is_null());
        assert_ne!(second, pointer);
    }
}
