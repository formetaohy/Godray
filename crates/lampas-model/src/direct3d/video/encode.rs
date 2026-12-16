use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use super::extension::MAX_VIDEO_CPU_BUFFER_BYTES;
use super::{Rect, VideoRational, get_option_object, put_option_object};

use crate::error::{Error, Result};

pub const VIDEO_ENCODER_CODEC_H264: i32 = 0;
pub const VIDEO_ENCODER_CODEC_HEVC: i32 = 1;
pub const VIDEO_ENCODER_CODEC_AV1: i32 = 2;

pub fn encoder_codec_name(codec: i32) -> &'static str {
    match codec {
        VIDEO_ENCODER_CODEC_H264 => "h264",
        VIDEO_ENCODER_CODEC_HEVC => "hevc",
        VIDEO_ENCODER_CODEC_AV1 => "av1",
        _ => "unknown",
    }
}

pub fn encoder_frame_type_name(codec: i32, frame_type: i32) -> &'static str {
    match (codec, frame_type) {
        (VIDEO_ENCODER_CODEC_H264 | VIDEO_ENCODER_CODEC_HEVC, 0) => "i",
        (VIDEO_ENCODER_CODEC_H264 | VIDEO_ENCODER_CODEC_HEVC, 1) => "p",
        (VIDEO_ENCODER_CODEC_H264 | VIDEO_ENCODER_CODEC_HEVC, 2) => "b",
        (VIDEO_ENCODER_CODEC_H264 | VIDEO_ENCODER_CODEC_HEVC, 3) => "idr",
        (VIDEO_ENCODER_CODEC_AV1, 0) => "key",
        (VIDEO_ENCODER_CODEC_AV1, 1) => "inter",
        (VIDEO_ENCODER_CODEC_AV1, 2) => "intra_only",
        (VIDEO_ENCODER_CODEC_AV1, 3) => "switch",
        (VIDEO_ENCODER_CODEC_AV1, 4) => "show_existing",
        _ => "unknown",
    }
}

fn put_i8(writer: &mut Writer, value: i8) {
    writer.u8(value as u8);
}

fn get_i8(reader: &mut Reader<'_>) -> Result<i8> {
    Ok(reader.u8()? as i8)
}

fn put_i16(writer: &mut Writer, value: i16) {
    writer.u16(value as u16);
}

fn get_i16(reader: &mut Reader<'_>) -> Result<i16> {
    Ok(reader.u16()? as i16)
}

fn put_i64(writer: &mut Writer, value: i64) {
    writer.u64(value as u64);
}

fn get_i64(reader: &mut Reader<'_>) -> Result<i64> {
    Ok(reader.u64()? as i64)
}

fn put_u32s(writer: &mut Writer, values: &[u32]) -> Result<()> {
    writer.count(values.len())?;
    for value in values {
        writer.u32(*value);
    }
    Ok(())
}

fn get_u32s(reader: &mut Reader<'_>) -> Result<Vec<u32>> {
    let count = reader.count()?;
    let mut values = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        values.push(reader.u32()?);
    }
    Ok(values)
}

fn put_i8s(writer: &mut Writer, values: &[i8]) -> Result<()> {
    writer.count(values.len())?;
    for value in values {
        put_i8(writer, *value);
    }
    Ok(())
}

fn get_i8s(reader: &mut Reader<'_>) -> Result<Vec<i8>> {
    let count = reader.count()?;
    let mut values = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        values.push(get_i8(reader)?);
    }
    Ok(values)
}

fn put_i16s(writer: &mut Writer, values: &[i16]) -> Result<()> {
    writer.count(values.len())?;
    for value in values {
        put_i16(writer, *value);
    }
    Ok(())
}

fn get_i16s(reader: &mut Reader<'_>) -> Result<Vec<i16>> {
    let count = reader.count()?;
    let mut values = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        values.push(get_i16(reader)?);
    }
    Ok(values)
}

fn put_motion_rects(writer: &mut Writer, rects: &[VideoEncoderMoveRect]) -> Result<()> {
    writer.count(rects.len())?;
    for rect in rects {
        writer.i32(rect.source_x);
        writer.i32(rect.source_y);
        writer.i32(rect.dest_left);
        writer.i32(rect.dest_top);
        writer.i32(rect.dest_right);
        writer.i32(rect.dest_bottom);
    }
    Ok(())
}

fn get_motion_rects(reader: &mut Reader<'_>) -> Result<Vec<VideoEncoderMoveRect>> {
    let count = reader.count()?;
    let mut rects = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        rects.push(VideoEncoderMoveRect {
            source_x: reader.i32()?,
            source_y: reader.i32()?,
            dest_left: reader.i32()?,
            dest_top: reader.i32()?,
            dest_right: reader.i32()?,
            dest_bottom: reader.i32()?,
        });
    }
    Ok(rects)
}

fn put_rects(writer: &mut Writer, rects: &[Rect]) -> Result<()> {
    writer.count(rects.len())?;
    for rect in rects {
        rect.encode(writer);
    }
    Ok(())
}

fn get_rects(reader: &mut Reader<'_>) -> Result<Vec<Rect>> {
    let count = reader.count()?;
    let mut rects = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        rects.push(Rect::decode(reader)?);
    }
    Ok(rects)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoEncoderCodecConfiguration {
    H264 {
        flags: u32,
        direct_mode: i32,
        deblocking_mode: i32,
    },
    Hevc {
        flags: u32,
        min_luma_cu: i32,
        max_luma_cu: i32,
        min_luma_tu: i32,
        max_luma_tu: i32,
        max_transform_hierarchy_depth_inter: u8,
        max_transform_hierarchy_depth_intra: u8,
    },
    Av1 {
        feature_flags: u32,
        order_hint_bits_minus1: u32,
    },
}

impl VideoEncoderCodecConfiguration {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::H264 {
                flags,
                direct_mode,
                deblocking_mode,
            } => {
                writer.u8(0);
                writer.u32(flags);
                writer.i32(direct_mode);
                writer.i32(deblocking_mode);
            }
            Self::Hevc {
                flags,
                min_luma_cu,
                max_luma_cu,
                min_luma_tu,
                max_luma_tu,
                max_transform_hierarchy_depth_inter,
                max_transform_hierarchy_depth_intra,
            } => {
                writer.u8(1);
                writer.u32(flags);
                writer.i32(min_luma_cu);
                writer.i32(max_luma_cu);
                writer.i32(min_luma_tu);
                writer.i32(max_luma_tu);
                writer.u8(max_transform_hierarchy_depth_inter);
                writer.u8(max_transform_hierarchy_depth_intra);
            }
            Self::Av1 {
                feature_flags,
                order_hint_bits_minus1,
            } => {
                writer.u8(2);
                writer.u32(feature_flags);
                writer.u32(order_hint_bits_minus1);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264 {
                flags: reader.u32()?,
                direct_mode: reader.i32()?,
                deblocking_mode: reader.i32()?,
            },
            1 => Self::Hevc {
                flags: reader.u32()?,
                min_luma_cu: reader.i32()?,
                max_luma_cu: reader.i32()?,
                min_luma_tu: reader.i32()?,
                max_luma_tu: reader.i32()?,
                max_transform_hierarchy_depth_inter: reader.u8()?,
                max_transform_hierarchy_depth_intra: reader.u8()?,
            },
            2 => Self::Av1 {
                feature_flags: reader.u32()?,
                order_hint_bits_minus1: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder codec configuration",
                    value: u32::from(value),
                });
            }
        })
    }

    pub const fn codec(self) -> i32 {
        match self {
            Self::H264 { .. } => VIDEO_ENCODER_CODEC_H264,
            Self::Hevc { .. } => VIDEO_ENCODER_CODEC_HEVC,
            Self::Av1 { .. } => VIDEO_ENCODER_CODEC_AV1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderDesc {
    pub node_mask: u32,
    pub flags: u32,
    pub codec: i32,
    pub profile: i32,
    pub input_format: u32,
    pub configuration: VideoEncoderCodecConfiguration,
    pub max_motion_estimation_precision: i32,
}

impl VideoEncoderDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.u32(self.node_mask);
        writer.u32(self.flags);
        writer.i32(self.codec);
        writer.i32(self.profile);
        writer.u32(self.input_format);
        self.configuration.encode(writer);
        writer.i32(self.max_motion_estimation_precision);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_mask: reader.u32()?,
            flags: reader.u32()?,
            codec: reader.i32()?,
            profile: reader.i32()?,
            input_format: reader.u32()?,
            configuration: VideoEncoderCodecConfiguration::decode(reader)?,
            max_motion_estimation_precision: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderResolution {
    pub width: u32,
    pub height: u32,
}

impl VideoEncoderResolution {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            height: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoEncoderLevel {
    H264(i32),
    Hevc { level: i32, tier: i32 },
    Av1 { level: i32, tier: i32 },
}

impl VideoEncoderLevel {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::H264(level) => {
                writer.u8(0);
                writer.i32(level);
            }
            Self::Hevc { level, tier } => {
                writer.u8(1);
                writer.i32(level);
                writer.i32(tier);
            }
            Self::Av1 { level, tier } => {
                writer.u8(2);
                writer.i32(level);
                writer.i32(tier);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264(reader.i32()?),
            1 => Self::Hevc {
                level: reader.i32()?,
                tier: reader.i32()?,
            },
            2 => Self::Av1 {
                level: reader.i32()?,
                tier: reader.i32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder level",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderHeapDesc {
    pub node_mask: u32,
    pub flags: u32,
    pub codec: i32,
    pub profile: i32,
    pub level: VideoEncoderLevel,
    pub resolutions: Vec<VideoEncoderResolution>,
    pub pow2_downscale_factor: Option<u32>,
}

impl VideoEncoderHeapDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.node_mask);
        writer.u32(self.flags);
        writer.i32(self.codec);
        writer.i32(self.profile);
        self.level.encode(writer);
        writer.count(self.resolutions.len())?;
        for resolution in &self.resolutions {
            resolution.encode(writer);
        }
        match self.pow2_downscale_factor {
            Some(factor) => {
                writer.bool(true);
                writer.u32(factor);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let node_mask = reader.u32()?;
        let flags = reader.u32()?;
        let codec = reader.i32()?;
        let profile = reader.i32()?;
        let level = VideoEncoderLevel::decode(reader)?;
        let count = reader.count()?;
        let mut resolutions = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            resolutions.push(VideoEncoderResolution::decode(reader)?);
        }
        let pow2_downscale_factor = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        Ok(Self {
            node_mask,
            flags,
            codec,
            profile,
            level,
            resolutions,
            pow2_downscale_factor,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderMetadataBuffer {
    pub buffer: Option<ObjectId>,
    pub offset: u64,
}

impl VideoEncoderMetadataBuffer {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.buffer);
        writer.u64(self.offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: get_option_object(reader)?,
            offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderReferenceFrame {
    pub texture: Option<ObjectId>,
    pub subresource: u32,
}

impl VideoEncoderReferenceFrame {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.texture);
        writer.u32(self.subresource);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            texture: get_option_object(reader)?,
            subresource: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderReconstructedPicture {
    pub texture: Option<ObjectId>,
    pub subresource: u32,
}

impl VideoEncoderReconstructedPicture {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.texture);
        writer.u32(self.subresource);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            texture: get_option_object(reader)?,
            subresource: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderSubregionBitstream {
    pub base_offset: u64,
    pub bitstream: Option<ObjectId>,
    pub size: Option<ObjectId>,
    pub offset_buffer: Option<ObjectId>,
    pub fence: Option<ObjectId>,
    pub fence_value: u64,
}

impl VideoEncoderSubregionBitstream {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.base_offset);
        put_option_object(writer, self.bitstream);
        put_option_object(writer, self.size);
        put_option_object(writer, self.offset_buffer);
        put_option_object(writer, self.fence);
        writer.u64(self.fence_value);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            base_offset: reader.u64()?,
            bitstream: get_option_object(reader)?,
            size: get_option_object(reader)?,
            offset_buffer: get_option_object(reader)?,
            fence: get_option_object(reader)?,
            fence_value: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoEncoderBitstreamOutput {
    FullFrame {
        buffer: Option<ObjectId>,
        frame_start_offset: u64,
    },
    Subregions {
        buffer_mode: i32,
        subregions: Vec<VideoEncoderSubregionBitstream>,
    },
}

impl VideoEncoderBitstreamOutput {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::FullFrame {
                buffer,
                frame_start_offset,
            } => {
                writer.u8(0);
                put_option_object(writer, *buffer);
                writer.u64(*frame_start_offset);
            }
            Self::Subregions {
                buffer_mode,
                subregions,
            } => {
                writer.u8(1);
                writer.i32(*buffer_mode);
                writer.count(subregions.len())?;
                for subregion in subregions {
                    subregion.encode(writer);
                }
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::FullFrame {
                buffer: get_option_object(reader)?,
                frame_start_offset: reader.u64()?,
            },
            1 => {
                let buffer_mode = reader.i32()?;
                let count = reader.count()?;
                let mut subregions = Vec::with_capacity(count.min(1 << 12));
                for _ in 0..count {
                    subregions.push(VideoEncoderSubregionBitstream::decode(reader)?);
                }
                Self::Subregions {
                    buffer_mode,
                    subregions,
                }
            }
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder bitstream output",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderFullFrameBitstream {
    pub buffer: Option<ObjectId>,
    pub frame_start_offset: u64,
}

impl VideoEncoderFullFrameBitstream {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.buffer);
        writer.u64(self.frame_start_offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: get_option_object(reader)?,
            frame_start_offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderOutputArguments {
    pub bitstream: VideoEncoderFullFrameBitstream,
    pub reconstructed_picture: VideoEncoderReconstructedPicture,
    pub output_metadata: VideoEncoderMetadataBuffer,
}

impl VideoEncoderOutputArguments {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.bitstream.encode(writer);
        self.reconstructed_picture.encode(writer);
        self.output_metadata.encode(writer);
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            bitstream: VideoEncoderFullFrameBitstream::decode(reader)?,
            reconstructed_picture: VideoEncoderReconstructedPicture::decode(reader)?,
            output_metadata: VideoEncoderMetadataBuffer::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderOutputArguments1 {
    pub bitstream: VideoEncoderBitstreamOutput,
    pub reconstructed_picture: VideoEncoderReconstructedPicture,
    pub output_metadata: VideoEncoderMetadataBuffer,
    pub frame_analysis_reconstructed_picture: Option<VideoEncoderReconstructedPicture>,
}

impl VideoEncoderOutputArguments1 {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.bitstream.encode(writer)?;
        self.reconstructed_picture.encode(writer);
        self.output_metadata.encode(writer);
        match self.frame_analysis_reconstructed_picture {
            Some(picture) => {
                writer.bool(true);
                picture.encode(writer);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let bitstream = VideoEncoderBitstreamOutput::decode(reader)?;
        let reconstructed_picture = VideoEncoderReconstructedPicture::decode(reader)?;
        let output_metadata = VideoEncoderMetadataBuffer::decode(reader)?;
        let frame_analysis_reconstructed_picture = if reader.bool()? {
            Some(VideoEncoderReconstructedPicture::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            bitstream,
            reconstructed_picture,
            output_metadata,
            frame_analysis_reconstructed_picture,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderIntraRefresh {
    pub mode: i32,
    pub duration: u32,
}

impl VideoEncoderIntraRefresh {
    fn encode(self, writer: &mut Writer) {
        writer.i32(self.mode);
        writer.u32(self.duration);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            mode: reader.i32()?,
            duration: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderCqp {
    pub intracoded_qp: u32,
    pub prev_ref_qp: u32,
    pub bidirectional_ref_qp: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderCqp1 {
    pub intracoded_qp: u32,
    pub prev_ref_qp: u32,
    pub bidirectional_ref_qp: u32,
    pub quality_vs_speed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderCbr {
    pub initial_qp: u32,
    pub min_qp: u32,
    pub max_qp: u32,
    pub max_frame_bit_size: u64,
    pub target_bit_rate: u64,
    pub vbv_capacity: u64,
    pub initial_vbv_fullness: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderCbr1 {
    pub initial_qp: u32,
    pub min_qp: u32,
    pub max_qp: u32,
    pub max_frame_bit_size: u64,
    pub target_bit_rate: u64,
    pub vbv_capacity: u64,
    pub initial_vbv_fullness: u64,
    pub quality_vs_speed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderVbr {
    pub initial_qp: u32,
    pub min_qp: u32,
    pub max_qp: u32,
    pub max_frame_bit_size: u64,
    pub target_avg_bit_rate: u64,
    pub peak_bit_rate: u64,
    pub vbv_capacity: u64,
    pub initial_vbv_fullness: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderVbr1 {
    pub initial_qp: u32,
    pub min_qp: u32,
    pub max_qp: u32,
    pub max_frame_bit_size: u64,
    pub target_avg_bit_rate: u64,
    pub peak_bit_rate: u64,
    pub vbv_capacity: u64,
    pub initial_vbv_fullness: u64,
    pub quality_vs_speed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderQvbr {
    pub initial_qp: u32,
    pub min_qp: u32,
    pub max_qp: u32,
    pub max_frame_bit_size: u64,
    pub target_avg_bit_rate: u64,
    pub peak_bit_rate: u64,
    pub constant_quality_target: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderQvbr1 {
    pub initial_qp: u32,
    pub min_qp: u32,
    pub max_qp: u32,
    pub max_frame_bit_size: u64,
    pub target_avg_bit_rate: u64,
    pub peak_bit_rate: u64,
    pub constant_quality_target: u32,
    pub vbv_capacity: u64,
    pub initial_vbv_fullness: u64,
    pub quality_vs_speed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoEncoderRateControlConfig {
    Cqp(VideoEncoderCqp),
    Cqp1(VideoEncoderCqp1),
    Cbr(VideoEncoderCbr),
    Cbr1(VideoEncoderCbr1),
    Vbr(VideoEncoderVbr),
    Vbr1(VideoEncoderVbr1),
    Qvbr(VideoEncoderQvbr),
    Qvbr1(VideoEncoderQvbr1),
    AbsoluteQpMap { quality_vs_speed: u32 },
}

impl VideoEncoderRateControlConfig {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Cqp(value) => {
                writer.u8(0);
                writer.u32(value.intracoded_qp);
                writer.u32(value.prev_ref_qp);
                writer.u32(value.bidirectional_ref_qp);
            }
            Self::Cqp1(value) => {
                writer.u8(1);
                writer.u32(value.intracoded_qp);
                writer.u32(value.prev_ref_qp);
                writer.u32(value.bidirectional_ref_qp);
                writer.u32(value.quality_vs_speed);
            }
            Self::Cbr(value) => {
                writer.u8(2);
                writer.u32(value.initial_qp);
                writer.u32(value.min_qp);
                writer.u32(value.max_qp);
                writer.u64(value.max_frame_bit_size);
                writer.u64(value.target_bit_rate);
                writer.u64(value.vbv_capacity);
                writer.u64(value.initial_vbv_fullness);
            }
            Self::Cbr1(value) => {
                writer.u8(3);
                writer.u32(value.initial_qp);
                writer.u32(value.min_qp);
                writer.u32(value.max_qp);
                writer.u64(value.max_frame_bit_size);
                writer.u64(value.target_bit_rate);
                writer.u64(value.vbv_capacity);
                writer.u64(value.initial_vbv_fullness);
                writer.u32(value.quality_vs_speed);
            }
            Self::Vbr(value) => {
                writer.u8(4);
                writer.u32(value.initial_qp);
                writer.u32(value.min_qp);
                writer.u32(value.max_qp);
                writer.u64(value.max_frame_bit_size);
                writer.u64(value.target_avg_bit_rate);
                writer.u64(value.peak_bit_rate);
                writer.u64(value.vbv_capacity);
                writer.u64(value.initial_vbv_fullness);
            }
            Self::Vbr1(value) => {
                writer.u8(5);
                writer.u32(value.initial_qp);
                writer.u32(value.min_qp);
                writer.u32(value.max_qp);
                writer.u64(value.max_frame_bit_size);
                writer.u64(value.target_avg_bit_rate);
                writer.u64(value.peak_bit_rate);
                writer.u64(value.vbv_capacity);
                writer.u64(value.initial_vbv_fullness);
                writer.u32(value.quality_vs_speed);
            }
            Self::Qvbr(value) => {
                writer.u8(6);
                writer.u32(value.initial_qp);
                writer.u32(value.min_qp);
                writer.u32(value.max_qp);
                writer.u64(value.max_frame_bit_size);
                writer.u64(value.target_avg_bit_rate);
                writer.u64(value.peak_bit_rate);
                writer.u32(value.constant_quality_target);
            }
            Self::Qvbr1(value) => {
                writer.u8(7);
                writer.u32(value.initial_qp);
                writer.u32(value.min_qp);
                writer.u32(value.max_qp);
                writer.u64(value.max_frame_bit_size);
                writer.u64(value.target_avg_bit_rate);
                writer.u64(value.peak_bit_rate);
                writer.u32(value.constant_quality_target);
                writer.u64(value.vbv_capacity);
                writer.u64(value.initial_vbv_fullness);
                writer.u32(value.quality_vs_speed);
            }
            Self::AbsoluteQpMap { quality_vs_speed } => {
                writer.u8(8);
                writer.u32(quality_vs_speed);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Cqp(VideoEncoderCqp {
                intracoded_qp: reader.u32()?,
                prev_ref_qp: reader.u32()?,
                bidirectional_ref_qp: reader.u32()?,
            }),
            1 => Self::Cqp1(VideoEncoderCqp1 {
                intracoded_qp: reader.u32()?,
                prev_ref_qp: reader.u32()?,
                bidirectional_ref_qp: reader.u32()?,
                quality_vs_speed: reader.u32()?,
            }),
            2 => Self::Cbr(VideoEncoderCbr {
                initial_qp: reader.u32()?,
                min_qp: reader.u32()?,
                max_qp: reader.u32()?,
                max_frame_bit_size: reader.u64()?,
                target_bit_rate: reader.u64()?,
                vbv_capacity: reader.u64()?,
                initial_vbv_fullness: reader.u64()?,
            }),
            3 => Self::Cbr1(VideoEncoderCbr1 {
                initial_qp: reader.u32()?,
                min_qp: reader.u32()?,
                max_qp: reader.u32()?,
                max_frame_bit_size: reader.u64()?,
                target_bit_rate: reader.u64()?,
                vbv_capacity: reader.u64()?,
                initial_vbv_fullness: reader.u64()?,
                quality_vs_speed: reader.u32()?,
            }),
            4 => Self::Vbr(VideoEncoderVbr {
                initial_qp: reader.u32()?,
                min_qp: reader.u32()?,
                max_qp: reader.u32()?,
                max_frame_bit_size: reader.u64()?,
                target_avg_bit_rate: reader.u64()?,
                peak_bit_rate: reader.u64()?,
                vbv_capacity: reader.u64()?,
                initial_vbv_fullness: reader.u64()?,
            }),
            5 => Self::Vbr1(VideoEncoderVbr1 {
                initial_qp: reader.u32()?,
                min_qp: reader.u32()?,
                max_qp: reader.u32()?,
                max_frame_bit_size: reader.u64()?,
                target_avg_bit_rate: reader.u64()?,
                peak_bit_rate: reader.u64()?,
                vbv_capacity: reader.u64()?,
                initial_vbv_fullness: reader.u64()?,
                quality_vs_speed: reader.u32()?,
            }),
            6 => Self::Qvbr(VideoEncoderQvbr {
                initial_qp: reader.u32()?,
                min_qp: reader.u32()?,
                max_qp: reader.u32()?,
                max_frame_bit_size: reader.u64()?,
                target_avg_bit_rate: reader.u64()?,
                peak_bit_rate: reader.u64()?,
                constant_quality_target: reader.u32()?,
            }),
            7 => Self::Qvbr1(VideoEncoderQvbr1 {
                initial_qp: reader.u32()?,
                min_qp: reader.u32()?,
                max_qp: reader.u32()?,
                max_frame_bit_size: reader.u64()?,
                target_avg_bit_rate: reader.u64()?,
                peak_bit_rate: reader.u64()?,
                constant_quality_target: reader.u32()?,
                vbv_capacity: reader.u64()?,
                initial_vbv_fullness: reader.u64()?,
                quality_vs_speed: reader.u32()?,
            }),
            8 => Self::AbsoluteQpMap {
                quality_vs_speed: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder rate control configuration",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderRateControl {
    pub mode: i32,
    pub flags: u32,
    pub configuration: Option<VideoEncoderRateControlConfig>,
    pub target_frame_rate: VideoRational,
}

impl VideoEncoderRateControl {
    fn encode(self, writer: &mut Writer) {
        writer.i32(self.mode);
        writer.u32(self.flags);
        match self.configuration {
            Some(configuration) => {
                writer.bool(true);
                configuration.encode(writer);
            }
            None => writer.bool(false),
        }
        self.target_frame_rate.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mode = reader.i32()?;
        let flags = reader.u32()?;
        let configuration = if reader.bool()? {
            Some(VideoEncoderRateControlConfig::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            mode,
            flags,
            configuration,
            target_frame_rate: VideoRational::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderAv1Tiles {
    pub row_count: u64,
    pub col_count: u64,
    pub row_heights: [u64; 64],
    pub col_widths: [u64; 64],
    pub context_update_tile_id: u64,
}

impl VideoEncoderAv1Tiles {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.row_count);
        writer.u64(self.col_count);
        for value in self.row_heights {
            writer.u64(value);
        }
        for value in self.col_widths {
            writer.u64(value);
        }
        writer.u64(self.context_update_tile_id);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let row_count = reader.u64()?;
        let col_count = reader.u64()?;
        let mut row_heights = [0u64; 64];
        for value in &mut row_heights {
            *value = reader.u64()?;
        }
        let mut col_widths = [0u64; 64];
        for value in &mut col_widths {
            *value = reader.u64()?;
        }
        Ok(Self {
            row_count,
            col_count,
            row_heights,
            col_widths,
            context_update_tile_id: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoEncoderSubregionLayout {
    None,
    Slices(u32),
    Av1Tiles(Box<VideoEncoderAv1Tiles>),
}

impl VideoEncoderSubregionLayout {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::None => writer.u8(0),
            Self::Slices(value) => {
                writer.u8(1);
                writer.u32(*value);
            }
            Self::Av1Tiles(tiles) => {
                writer.u8(2);
                tiles.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::None,
            1 => Self::Slices(reader.u32()?),
            2 => Self::Av1Tiles(Box::new(VideoEncoderAv1Tiles::decode(reader)?)),
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder subregion layout",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoEncoderGopStructure {
    H264 {
        gop_length: u32,
        p_picture_period: u32,
        pic_order_cnt_type: u8,
        log2_max_frame_num_minus4: u8,
        log2_max_pic_order_cnt_lsb_minus4: u8,
    },
    Hevc {
        gop_length: u32,
        p_picture_period: u32,
        log2_max_pic_order_cnt_lsb_minus4: u8,
    },
    Av1 {
        intra_distance: u32,
        inter_frame_period: u32,
    },
}

impl VideoEncoderGopStructure {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::H264 {
                gop_length,
                p_picture_period,
                pic_order_cnt_type,
                log2_max_frame_num_minus4,
                log2_max_pic_order_cnt_lsb_minus4,
            } => {
                writer.u8(0);
                writer.u32(gop_length);
                writer.u32(p_picture_period);
                writer.u8(pic_order_cnt_type);
                writer.u8(log2_max_frame_num_minus4);
                writer.u8(log2_max_pic_order_cnt_lsb_minus4);
            }
            Self::Hevc {
                gop_length,
                p_picture_period,
                log2_max_pic_order_cnt_lsb_minus4,
            } => {
                writer.u8(1);
                writer.u32(gop_length);
                writer.u32(p_picture_period);
                writer.u8(log2_max_pic_order_cnt_lsb_minus4);
            }
            Self::Av1 {
                intra_distance,
                inter_frame_period,
            } => {
                writer.u8(2);
                writer.u32(intra_distance);
                writer.u32(inter_frame_period);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264 {
                gop_length: reader.u32()?,
                p_picture_period: reader.u32()?,
                pic_order_cnt_type: reader.u8()?,
                log2_max_frame_num_minus4: reader.u8()?,
                log2_max_pic_order_cnt_lsb_minus4: reader.u8()?,
            },
            1 => Self::Hevc {
                gop_length: reader.u32()?,
                p_picture_period: reader.u32()?,
                log2_max_pic_order_cnt_lsb_minus4: reader.u8()?,
            },
            2 => Self::Av1 {
                intra_distance: reader.u32()?,
                inter_frame_period: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder gop structure",
                    value: u32::from(value),
                });
            }
        })
    }

    pub const fn codec(self) -> i32 {
        match self {
            Self::H264 { .. } => VIDEO_ENCODER_CODEC_H264,
            Self::Hevc { .. } => VIDEO_ENCODER_CODEC_HEVC,
            Self::Av1 { .. } => VIDEO_ENCODER_CODEC_AV1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderSequenceControl {
    pub flags: u32,
    pub intra_refresh: VideoEncoderIntraRefresh,
    pub rate_control: VideoEncoderRateControl,
    pub resolution: VideoEncoderResolution,
    pub layout_mode: i32,
    pub subregions: VideoEncoderSubregionLayout,
    pub gop: VideoEncoderGopStructure,
}

impl VideoEncoderSequenceControl {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.flags);
        self.intra_refresh.encode(writer);
        self.rate_control.encode(writer);
        self.resolution.encode(writer);
        writer.i32(self.layout_mode);
        self.subregions.encode(writer);
        self.gop.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            intra_refresh: VideoEncoderIntraRefresh::decode(reader)?,
            rate_control: VideoEncoderRateControl::decode(reader)?,
            resolution: VideoEncoderResolution::decode(reader)?,
            layout_mode: reader.i32()?,
            subregions: VideoEncoderSubregionLayout::decode(reader)?,
            gop: VideoEncoderGopStructure::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderH264ReferenceDescriptor {
    pub reconstructed_picture_resource_index: u32,
    pub is_long_term_reference: bool,
    pub long_term_picture_idx: u32,
    pub picture_order_count_number: u32,
    pub frame_decoding_order_number: u32,
    pub temporal_layer_index: u32,
}

impl VideoEncoderH264ReferenceDescriptor {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.reconstructed_picture_resource_index);
        writer.bool(self.is_long_term_reference);
        writer.u32(self.long_term_picture_idx);
        writer.u32(self.picture_order_count_number);
        writer.u32(self.frame_decoding_order_number);
        writer.u32(self.temporal_layer_index);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            reconstructed_picture_resource_index: reader.u32()?,
            is_long_term_reference: reader.bool()?,
            long_term_picture_idx: reader.u32()?,
            picture_order_count_number: reader.u32()?,
            frame_decoding_order_number: reader.u32()?,
            temporal_layer_index: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderH264MarkingOperation {
    pub memory_management_control_operation: u8,
    pub difference_of_pic_nums_minus1: u32,
    pub long_term_pic_num: u32,
    pub long_term_frame_idx: u32,
    pub max_long_term_frame_idx_plus1: u32,
}

impl VideoEncoderH264MarkingOperation {
    fn encode(self, writer: &mut Writer) {
        writer.u8(self.memory_management_control_operation);
        writer.u32(self.difference_of_pic_nums_minus1);
        writer.u32(self.long_term_pic_num);
        writer.u32(self.long_term_frame_idx);
        writer.u32(self.max_long_term_frame_idx_plus1);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            memory_management_control_operation: reader.u8()?,
            difference_of_pic_nums_minus1: reader.u32()?,
            long_term_pic_num: reader.u32()?,
            long_term_frame_idx: reader.u32()?,
            max_long_term_frame_idx_plus1: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderH264ListModification {
    pub modification_of_pic_nums_idc: u8,
    pub abs_diff_pic_num_minus1: u32,
    pub long_term_pic_num: u32,
}

impl VideoEncoderH264ListModification {
    fn encode(self, writer: &mut Writer) {
        writer.u8(self.modification_of_pic_nums_idc);
        writer.u32(self.abs_diff_pic_num_minus1);
        writer.u32(self.long_term_pic_num);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            modification_of_pic_nums_idc: reader.u8()?,
            abs_diff_pic_num_minus1: reader.u32()?,
            long_term_pic_num: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderH264PictureData {
    pub flags: u32,
    pub frame_type: i32,
    pub pic_parameter_set_id: u32,
    pub idr_pic_id: u32,
    pub picture_order_count_number: u32,
    pub frame_decoding_order_number: u32,
    pub temporal_layer_index: u32,
    pub list0_reference_frames: Vec<u32>,
    pub list1_reference_frames: Vec<u32>,
    pub reference_frames: Vec<VideoEncoderH264ReferenceDescriptor>,
    pub adaptive_ref_pic_marking_mode_flag: u8,
    pub ref_pic_marking_operations: Vec<VideoEncoderH264MarkingOperation>,
    pub list0_ref_pic_modifications: Vec<VideoEncoderH264ListModification>,
    pub list1_ref_pic_modifications: Vec<VideoEncoderH264ListModification>,
    pub qp_map: Vec<i8>,
}

impl VideoEncoderH264PictureData {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.i32(self.frame_type);
        writer.u32(self.pic_parameter_set_id);
        writer.u32(self.idr_pic_id);
        writer.u32(self.picture_order_count_number);
        writer.u32(self.frame_decoding_order_number);
        writer.u32(self.temporal_layer_index);
        put_u32s(writer, &self.list0_reference_frames)?;
        put_u32s(writer, &self.list1_reference_frames)?;
        writer.count(self.reference_frames.len())?;
        for frame in &self.reference_frames {
            frame.encode(writer);
        }
        writer.u8(self.adaptive_ref_pic_marking_mode_flag);
        writer.count(self.ref_pic_marking_operations.len())?;
        for operation in &self.ref_pic_marking_operations {
            operation.encode(writer);
        }
        writer.count(self.list0_ref_pic_modifications.len())?;
        for modification in &self.list0_ref_pic_modifications {
            modification.encode(writer);
        }
        writer.count(self.list1_ref_pic_modifications.len())?;
        for modification in &self.list1_ref_pic_modifications {
            modification.encode(writer);
        }
        put_i8s(writer, &self.qp_map)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags = reader.u32()?;
        let frame_type = reader.i32()?;
        let pic_parameter_set_id = reader.u32()?;
        let idr_pic_id = reader.u32()?;
        let picture_order_count_number = reader.u32()?;
        let frame_decoding_order_number = reader.u32()?;
        let temporal_layer_index = reader.u32()?;
        let list0_reference_frames = get_u32s(reader)?;
        let list1_reference_frames = get_u32s(reader)?;
        let count = reader.count()?;
        let mut reference_frames = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            reference_frames.push(VideoEncoderH264ReferenceDescriptor::decode(reader)?);
        }
        let adaptive_ref_pic_marking_mode_flag = reader.u8()?;
        let count = reader.count()?;
        let mut ref_pic_marking_operations = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            ref_pic_marking_operations.push(VideoEncoderH264MarkingOperation::decode(reader)?);
        }
        let count = reader.count()?;
        let mut list0_ref_pic_modifications = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            list0_ref_pic_modifications.push(VideoEncoderH264ListModification::decode(reader)?);
        }
        let count = reader.count()?;
        let mut list1_ref_pic_modifications = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            list1_ref_pic_modifications.push(VideoEncoderH264ListModification::decode(reader)?);
        }
        let qp_map = get_i8s(reader)?;
        Ok(Self {
            flags,
            frame_type,
            pic_parameter_set_id,
            idr_pic_id,
            picture_order_count_number,
            frame_decoding_order_number,
            temporal_layer_index,
            list0_reference_frames,
            list1_reference_frames,
            reference_frames,
            adaptive_ref_pic_marking_mode_flag,
            ref_pic_marking_operations,
            list0_ref_pic_modifications,
            list1_ref_pic_modifications,
            qp_map,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderHevcReferenceDescriptor {
    pub reconstructed_picture_resource_index: u32,
    pub is_ref_used_by_current_pic: bool,
    pub is_long_term_reference: bool,
    pub picture_order_count_number: u32,
    pub temporal_layer_index: u32,
}

impl VideoEncoderHevcReferenceDescriptor {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.reconstructed_picture_resource_index);
        writer.bool(self.is_ref_used_by_current_pic);
        writer.bool(self.is_long_term_reference);
        writer.u32(self.picture_order_count_number);
        writer.u32(self.temporal_layer_index);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            reconstructed_picture_resource_index: reader.u32()?,
            is_ref_used_by_current_pic: reader.bool()?,
            is_long_term_reference: reader.bool()?,
            picture_order_count_number: reader.u32()?,
            temporal_layer_index: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderHevcPictureData {
    pub flags: u32,
    pub frame_type: i32,
    pub slice_pic_parameter_set_id: u32,
    pub picture_order_count_number: u32,
    pub temporal_layer_index: u32,
    pub list0_reference_frames: Vec<u32>,
    pub list1_reference_frames: Vec<u32>,
    pub reference_frames: Vec<VideoEncoderHevcReferenceDescriptor>,
    pub list0_ref_pic_modifications: Vec<u32>,
    pub list1_ref_pic_modifications: Vec<u32>,
    pub qp_map: Vec<i8>,
}

impl VideoEncoderHevcPictureData {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.i32(self.frame_type);
        writer.u32(self.slice_pic_parameter_set_id);
        writer.u32(self.picture_order_count_number);
        writer.u32(self.temporal_layer_index);
        put_u32s(writer, &self.list0_reference_frames)?;
        put_u32s(writer, &self.list1_reference_frames)?;
        writer.count(self.reference_frames.len())?;
        for frame in &self.reference_frames {
            frame.encode(writer);
        }
        put_u32s(writer, &self.list0_ref_pic_modifications)?;
        put_u32s(writer, &self.list1_ref_pic_modifications)?;
        put_i8s(writer, &self.qp_map)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags = reader.u32()?;
        let frame_type = reader.i32()?;
        let slice_pic_parameter_set_id = reader.u32()?;
        let picture_order_count_number = reader.u32()?;
        let temporal_layer_index = reader.u32()?;
        let list0_reference_frames = get_u32s(reader)?;
        let list1_reference_frames = get_u32s(reader)?;
        let count = reader.count()?;
        let mut reference_frames = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            reference_frames.push(VideoEncoderHevcReferenceDescriptor::decode(reader)?);
        }
        let list0_ref_pic_modifications = get_u32s(reader)?;
        let list1_ref_pic_modifications = get_u32s(reader)?;
        let qp_map = get_i8s(reader)?;
        Ok(Self {
            flags,
            frame_type,
            slice_pic_parameter_set_id,
            picture_order_count_number,
            temporal_layer_index,
            list0_reference_frames,
            list1_reference_frames,
            reference_frames,
            list0_ref_pic_modifications,
            list1_ref_pic_modifications,
            qp_map,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderHevcPictureDataExtension {
    pub diff_cu_chroma_qp_offset_depth: u8,
    pub log2_sao_offset_scale_luma: u8,
    pub log2_sao_offset_scale_chroma: u8,
    pub log2_max_transform_skip_block_size_minus2: u8,
    pub chroma_qp_offset_list_len_minus1: u8,
    pub cb_qp_offset_list: [i8; 6],
    pub cr_qp_offset_list: [i8; 6],
}

impl VideoEncoderHevcPictureDataExtension {
    fn encode(&self, writer: &mut Writer) {
        writer.u8(self.diff_cu_chroma_qp_offset_depth);
        writer.u8(self.log2_sao_offset_scale_luma);
        writer.u8(self.log2_sao_offset_scale_chroma);
        writer.u8(self.log2_max_transform_skip_block_size_minus2);
        writer.u8(self.chroma_qp_offset_list_len_minus1);
        for value in self.cb_qp_offset_list {
            put_i8(writer, value);
        }
        for value in self.cr_qp_offset_list {
            put_i8(writer, value);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let diff_cu_chroma_qp_offset_depth = reader.u8()?;
        let log2_sao_offset_scale_luma = reader.u8()?;
        let log2_sao_offset_scale_chroma = reader.u8()?;
        let log2_max_transform_skip_block_size_minus2 = reader.u8()?;
        let chroma_qp_offset_list_len_minus1 = reader.u8()?;
        let mut cb_qp_offset_list = [0i8; 6];
        for value in &mut cb_qp_offset_list {
            *value = get_i8(reader)?;
        }
        let mut cr_qp_offset_list = [0i8; 6];
        for value in &mut cr_qp_offset_list {
            *value = get_i8(reader)?;
        }
        Ok(Self {
            diff_cu_chroma_qp_offset_depth,
            log2_sao_offset_scale_luma,
            log2_sao_offset_scale_chroma,
            log2_max_transform_skip_block_size_minus2,
            chroma_qp_offset_list_len_minus1,
            cb_qp_offset_list,
            cr_qp_offset_list,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1WarpedMotionInfo {
    pub transformation_type: i32,
    pub transformation_matrix: [i32; 8],
    pub invalid_affine_set: bool,
}

impl VideoEncoderAv1WarpedMotionInfo {
    fn encode(self, writer: &mut Writer) {
        writer.i32(self.transformation_type);
        for value in self.transformation_matrix {
            writer.i32(value);
        }
        writer.bool(self.invalid_affine_set);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let transformation_type = reader.i32()?;
        let mut transformation_matrix = [0i32; 8];
        for value in &mut transformation_matrix {
            *value = reader.i32()?;
        }
        Ok(Self {
            transformation_type,
            transformation_matrix,
            invalid_affine_set: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1ReferenceDescriptor {
    pub reconstructed_picture_resource_index: u32,
    pub temporal_layer_index_plus1: u32,
    pub spatial_layer_index_plus1: u32,
    pub frame_type: i32,
    pub warped_motion_info: VideoEncoderAv1WarpedMotionInfo,
    pub order_hint: u32,
    pub picture_index: u32,
}

impl VideoEncoderAv1ReferenceDescriptor {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.reconstructed_picture_resource_index);
        writer.u32(self.temporal_layer_index_plus1);
        writer.u32(self.spatial_layer_index_plus1);
        writer.i32(self.frame_type);
        self.warped_motion_info.encode(writer);
        writer.u32(self.order_hint);
        writer.u32(self.picture_index);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            reconstructed_picture_resource_index: reader.u32()?,
            temporal_layer_index_plus1: reader.u32()?,
            spatial_layer_index_plus1: reader.u32()?,
            frame_type: reader.i32()?,
            warped_motion_info: VideoEncoderAv1WarpedMotionInfo::decode(reader)?,
            order_hint: reader.u32()?,
            picture_index: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1RestorationConfig {
    pub frame_restoration_type: [i32; 3],
    pub loop_restoration_pixel_size: [i32; 3],
}

impl VideoEncoderAv1RestorationConfig {
    fn encode(self, writer: &mut Writer) {
        for value in self.frame_restoration_type {
            writer.i32(value);
        }
        for value in self.loop_restoration_pixel_size {
            writer.i32(value);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut frame_restoration_type = [0i32; 3];
        for value in &mut frame_restoration_type {
            *value = reader.i32()?;
        }
        let mut loop_restoration_pixel_size = [0i32; 3];
        for value in &mut loop_restoration_pixel_size {
            *value = reader.i32()?;
        }
        Ok(Self {
            frame_restoration_type,
            loop_restoration_pixel_size,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1LoopFilter {
    pub level: [u64; 2],
    pub level_u: u64,
    pub level_v: u64,
    pub sharpness_level: u64,
    pub delta_enabled: u64,
    pub update_ref_delta: u64,
    pub ref_deltas: [i64; 8],
    pub update_mode_delta: u64,
    pub mode_deltas: [i64; 2],
}

impl VideoEncoderAv1LoopFilter {
    fn encode(self, writer: &mut Writer) {
        for value in self.level {
            writer.u64(value);
        }
        writer.u64(self.level_u);
        writer.u64(self.level_v);
        writer.u64(self.sharpness_level);
        writer.u64(self.delta_enabled);
        writer.u64(self.update_ref_delta);
        for value in self.ref_deltas {
            put_i64(writer, value);
        }
        writer.u64(self.update_mode_delta);
        for value in self.mode_deltas {
            put_i64(writer, value);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut level = [0u64; 2];
        for value in &mut level {
            *value = reader.u64()?;
        }
        let level_u = reader.u64()?;
        let level_v = reader.u64()?;
        let sharpness_level = reader.u64()?;
        let delta_enabled = reader.u64()?;
        let update_ref_delta = reader.u64()?;
        let mut ref_deltas = [0i64; 8];
        for value in &mut ref_deltas {
            *value = get_i64(reader)?;
        }
        let update_mode_delta = reader.u64()?;
        let mut mode_deltas = [0i64; 2];
        for value in &mut mode_deltas {
            *value = get_i64(reader)?;
        }
        Ok(Self {
            level,
            level_u,
            level_v,
            sharpness_level,
            delta_enabled,
            update_ref_delta,
            ref_deltas,
            update_mode_delta,
            mode_deltas,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1LoopFilterDelta {
    pub present: u64,
    pub multi: u64,
    pub res: u64,
}

impl VideoEncoderAv1LoopFilterDelta {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.present);
        writer.u64(self.multi);
        writer.u64(self.res);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            present: reader.u64()?,
            multi: reader.u64()?,
            res: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1Quantization {
    pub base_q_index: u64,
    pub y_dc_delta_q: i64,
    pub u_dc_delta_q: i64,
    pub u_ac_delta_q: i64,
    pub v_dc_delta_q: i64,
    pub v_ac_delta_q: i64,
    pub using_q_matrix: u64,
    pub q_matrix_y: u64,
    pub q_matrix_u: u64,
    pub q_matrix_v: u64,
}

impl VideoEncoderAv1Quantization {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.base_q_index);
        put_i64(writer, self.y_dc_delta_q);
        put_i64(writer, self.u_dc_delta_q);
        put_i64(writer, self.u_ac_delta_q);
        put_i64(writer, self.v_dc_delta_q);
        put_i64(writer, self.v_ac_delta_q);
        writer.u64(self.using_q_matrix);
        writer.u64(self.q_matrix_y);
        writer.u64(self.q_matrix_u);
        writer.u64(self.q_matrix_v);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            base_q_index: reader.u64()?,
            y_dc_delta_q: get_i64(reader)?,
            u_dc_delta_q: get_i64(reader)?,
            u_ac_delta_q: get_i64(reader)?,
            v_dc_delta_q: get_i64(reader)?,
            v_ac_delta_q: get_i64(reader)?,
            using_q_matrix: reader.u64()?,
            q_matrix_y: reader.u64()?,
            q_matrix_u: reader.u64()?,
            q_matrix_v: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1QuantizationDelta {
    pub delta_q_present: u64,
    pub delta_q_res: u64,
}

impl VideoEncoderAv1QuantizationDelta {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.delta_q_present);
        writer.u64(self.delta_q_res);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            delta_q_present: reader.u64()?,
            delta_q_res: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1Cdef {
    pub bits: u64,
    pub damping_minus3: u64,
    pub y_pri_strength: [u64; 8],
    pub uv_pri_strength: [u64; 8],
    pub y_sec_strength: [u64; 8],
    pub uv_sec_strength: [u64; 8],
}

impl VideoEncoderAv1Cdef {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.bits);
        writer.u64(self.damping_minus3);
        for values in [
            self.y_pri_strength,
            self.uv_pri_strength,
            self.y_sec_strength,
            self.uv_sec_strength,
        ] {
            for value in values {
                writer.u64(value);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let bits = reader.u64()?;
        let damping_minus3 = reader.u64()?;
        let mut arrays = [[0u64; 8]; 4];
        for array in &mut arrays {
            for value in array {
                *value = reader.u64()?;
            }
        }
        Ok(Self {
            bits,
            damping_minus3,
            y_pri_strength: arrays[0],
            uv_pri_strength: arrays[1],
            y_sec_strength: arrays[2],
            uv_sec_strength: arrays[3],
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1SegmentationData {
    pub enabled_features: u64,
    pub feature_value: [i64; 8],
}

impl VideoEncoderAv1SegmentationData {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.enabled_features);
        for value in self.feature_value {
            put_i64(writer, value);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let enabled_features = reader.u64()?;
        let mut feature_value = [0i64; 8];
        for value in &mut feature_value {
            *value = get_i64(reader)?;
        }
        Ok(Self {
            enabled_features,
            feature_value,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoEncoderAv1SegmentationConfig {
    pub update_map: u64,
    pub temporal_update: u64,
    pub update_data: u64,
    pub num_segments: u64,
    pub segments_data: [VideoEncoderAv1SegmentationData; 8],
}

impl VideoEncoderAv1SegmentationConfig {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.update_map);
        writer.u64(self.temporal_update);
        writer.u64(self.update_data);
        writer.u64(self.num_segments);
        for segment in self.segments_data {
            segment.encode(writer);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let update_map = reader.u64()?;
        let temporal_update = reader.u64()?;
        let update_data = reader.u64()?;
        let num_segments = reader.u64()?;
        let mut segments_data = [VideoEncoderAv1SegmentationData::default(); 8];
        for segment in &mut segments_data {
            *segment = VideoEncoderAv1SegmentationData::decode(reader)?;
        }
        Ok(Self {
            update_map,
            temporal_update,
            update_data,
            num_segments,
            segments_data,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderAv1PictureData {
    pub flags: u32,
    pub frame_type: i32,
    pub compound_prediction_type: i32,
    pub interpolation_filter: i32,
    pub frame_restoration_config: VideoEncoderAv1RestorationConfig,
    pub tx_mode: i32,
    pub super_res_denominator: u32,
    pub order_hint: u32,
    pub picture_index: u32,
    pub temporal_layer_index_plus1: u32,
    pub spatial_layer_index_plus1: u32,
    pub reference_frames: [VideoEncoderAv1ReferenceDescriptor; 8],
    pub reference_indices: [u32; 7],
    pub primary_ref_frame: u32,
    pub refresh_frame_flags: u32,
    pub loop_filter: VideoEncoderAv1LoopFilter,
    pub loop_filter_delta: VideoEncoderAv1LoopFilterDelta,
    pub quantization: VideoEncoderAv1Quantization,
    pub quantization_delta: VideoEncoderAv1QuantizationDelta,
    pub cdef: VideoEncoderAv1Cdef,
    pub qp_map: Vec<i16>,
    pub custom_segmentation: VideoEncoderAv1SegmentationConfig,
    pub custom_segments_map: Vec<u8>,
}

impl VideoEncoderAv1PictureData {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.i32(self.frame_type);
        writer.i32(self.compound_prediction_type);
        writer.i32(self.interpolation_filter);
        self.frame_restoration_config.encode(writer);
        writer.i32(self.tx_mode);
        writer.u32(self.super_res_denominator);
        writer.u32(self.order_hint);
        writer.u32(self.picture_index);
        writer.u32(self.temporal_layer_index_plus1);
        writer.u32(self.spatial_layer_index_plus1);
        for frame in &self.reference_frames {
            frame.encode(writer);
        }
        for value in self.reference_indices {
            writer.u32(value);
        }
        writer.u32(self.primary_ref_frame);
        writer.u32(self.refresh_frame_flags);
        self.loop_filter.encode(writer);
        self.loop_filter_delta.encode(writer);
        self.quantization.encode(writer);
        self.quantization_delta.encode(writer);
        self.cdef.encode(writer);
        put_i16s(writer, &self.qp_map)?;
        self.custom_segmentation.encode(writer);
        writer.count(self.custom_segments_map.len())?;
        writer.bytes(&self.custom_segments_map);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags = reader.u32()?;
        let frame_type = reader.i32()?;
        let compound_prediction_type = reader.i32()?;
        let interpolation_filter = reader.i32()?;
        let frame_restoration_config = VideoEncoderAv1RestorationConfig::decode(reader)?;
        let tx_mode = reader.i32()?;
        let super_res_denominator = reader.u32()?;
        let order_hint = reader.u32()?;
        let picture_index = reader.u32()?;
        let temporal_layer_index_plus1 = reader.u32()?;
        let spatial_layer_index_plus1 = reader.u32()?;
        let mut reference_frames = [VideoEncoderAv1ReferenceDescriptor::default(); 8];
        for frame in &mut reference_frames {
            *frame = VideoEncoderAv1ReferenceDescriptor::decode(reader)?;
        }
        let mut reference_indices = [0u32; 7];
        for value in &mut reference_indices {
            *value = reader.u32()?;
        }
        let primary_ref_frame = reader.u32()?;
        let refresh_frame_flags = reader.u32()?;
        let loop_filter = VideoEncoderAv1LoopFilter::decode(reader)?;
        let loop_filter_delta = VideoEncoderAv1LoopFilterDelta::decode(reader)?;
        let quantization = VideoEncoderAv1Quantization::decode(reader)?;
        let quantization_delta = VideoEncoderAv1QuantizationDelta::decode(reader)?;
        let cdef = VideoEncoderAv1Cdef::decode(reader)?;
        let qp_map = get_i16s(reader)?;
        let custom_segmentation = VideoEncoderAv1SegmentationConfig::decode(reader)?;
        let custom_segments_map = reader.bytes()?;
        Ok(Self {
            flags,
            frame_type,
            compound_prediction_type,
            interpolation_filter,
            frame_restoration_config,
            tx_mode,
            super_res_denominator,
            order_hint,
            picture_index,
            temporal_layer_index_plus1,
            spatial_layer_index_plus1,
            reference_frames,
            reference_indices,
            primary_ref_frame,
            refresh_frame_flags,
            loop_filter,
            loop_filter_delta,
            quantization,
            quantization_delta,
            cdef,
            qp_map,
            custom_segmentation,
            custom_segments_map,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoEncoderPictureData {
    H264(Box<VideoEncoderH264PictureData>),
    Hevc {
        base: Box<VideoEncoderHevcPictureData>,
        extension: Option<Box<VideoEncoderHevcPictureDataExtension>>,
        num_ref_idx_l0_active_minus1: Option<u32>,
        num_ref_idx_l1_active_minus1: Option<u32>,
    },
    Av1(Box<VideoEncoderAv1PictureData>),
}

impl VideoEncoderPictureData {
    pub const fn codec(&self) -> i32 {
        match self {
            Self::H264(_) => VIDEO_ENCODER_CODEC_H264,
            Self::Hevc { .. } => VIDEO_ENCODER_CODEC_HEVC,
            Self::Av1(_) => VIDEO_ENCODER_CODEC_AV1,
        }
    }

    pub fn frame_type(&self) -> i32 {
        match self {
            Self::H264(data) => data.frame_type,
            Self::Hevc { base, .. } => base.frame_type,
            Self::Av1(data) => data.frame_type,
        }
    }

    pub fn qp_map_len(&self) -> usize {
        match self {
            Self::H264(data) => data.qp_map.len(),
            Self::Hevc { base, .. } => base.qp_map.len(),
            Self::Av1(data) => data.qp_map.len(),
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::H264(data) => {
                writer.u8(0);
                data.encode(writer)?;
            }
            Self::Hevc {
                base,
                extension,
                num_ref_idx_l0_active_minus1,
                num_ref_idx_l1_active_minus1,
            } => {
                writer.u8(1);
                base.encode(writer)?;
                match extension {
                    Some(extension) => {
                        writer.bool(true);
                        extension.encode(writer);
                    }
                    None => writer.bool(false),
                }
                match (num_ref_idx_l0_active_minus1, num_ref_idx_l1_active_minus1) {
                    (Some(left), Some(right)) => {
                        writer.bool(true);
                        writer.u32(*left);
                        writer.u32(*right);
                    }
                    (None, None) => writer.bool(false),
                    _ => {
                        return Err(Error::UnknownTag {
                            kind: "video encoder hevc reference override",
                            value: 1,
                        });
                    }
                }
            }
            Self::Av1(data) => {
                writer.u8(2);
                data.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264(Box::new(VideoEncoderH264PictureData::decode(reader)?)),
            1 => {
                let base = Box::new(VideoEncoderHevcPictureData::decode(reader)?);
                let extension = if reader.bool()? {
                    Some(Box::new(VideoEncoderHevcPictureDataExtension::decode(
                        reader,
                    )?))
                } else {
                    None
                };
                let (num_ref_idx_l0_active_minus1, num_ref_idx_l1_active_minus1) =
                    if reader.bool()? {
                        (Some(reader.u32()?), Some(reader.u32()?))
                    } else {
                        (None, None)
                    };
                Self::Hevc {
                    base,
                    extension,
                    num_ref_idx_l0_active_minus1,
                    num_ref_idx_l1_active_minus1,
                }
            }
            2 => Self::Av1(Box::new(VideoEncoderAv1PictureData::decode(reader)?)),
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder picture data",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderMoveRect {
    pub source_x: i32,
    pub source_y: i32,
    pub dest_left: i32,
    pub dest_top: i32,
    pub dest_right: i32,
    pub dest_bottom: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderMoveRegions {
    pub motion_search_mode: i32,
    pub search_deviation_limit: u32,
    pub source_dpb_frame_reference: u32,
    pub motion_unit_precision: i32,
    pub flags: u32,
    pub regions: Vec<VideoEncoderMoveRect>,
}

impl VideoEncoderMoveRegions {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.i32(self.motion_search_mode);
        writer.u32(self.search_deviation_limit);
        writer.u32(self.source_dpb_frame_reference);
        writer.i32(self.motion_unit_precision);
        writer.u32(self.flags);
        put_motion_rects(writer, &self.regions)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            motion_search_mode: reader.i32()?,
            search_deviation_limit: reader.u32()?,
            source_dpb_frame_reference: reader.u32()?,
            motion_unit_precision: reader.i32()?,
            flags: reader.u32()?,
            regions: get_motion_rects(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoEncoderFrameMotionVectors {
    Gpu(ObjectId),
    Cpu(VideoEncoderMoveRegions),
}

impl VideoEncoderFrameMotionVectors {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Gpu(resource) => {
                writer.u8(0);
                writer.u32(resource.raw());
            }
            Self::Cpu(value) => {
                writer.u8(1);
                value.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Gpu(ObjectId::from_raw(reader.u32()?)),
            1 => Self::Cpu(VideoEncoderMoveRegions::decode(reader)?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder frame motion vectors",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoEncoderDirtyRegions {
    Gpu(ObjectId),
    Cpu {
        full_frame_identical: bool,
        map_values_type: i32,
        source_dpb_frame_reference: u32,
        rects: Vec<Rect>,
    },
}

impl VideoEncoderDirtyRegions {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Gpu(resource) => {
                writer.u8(0);
                writer.u32(resource.raw());
            }
            Self::Cpu {
                full_frame_identical,
                map_values_type,
                source_dpb_frame_reference,
                rects,
            } => {
                writer.u8(1);
                writer.bool(*full_frame_identical);
                writer.i32(*map_values_type);
                writer.u32(*source_dpb_frame_reference);
                put_rects(writer, rects)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Gpu(ObjectId::from_raw(reader.u32()?)),
            1 => Self::Cpu {
                full_frame_identical: reader.bool()?,
                map_values_type: reader.i32()?,
                source_dpb_frame_reference: reader.u32()?,
                rects: get_rects(reader)?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder dirty regions",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderFrameAnalysis {
    pub downscaled_frame: Option<ObjectId>,
    pub subresource: u64,
    pub downscaled_references: Vec<VideoEncoderReferenceFrame>,
}

impl VideoEncoderFrameAnalysis {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_object(writer, self.downscaled_frame);
        writer.u64(self.subresource);
        writer.count(self.downscaled_references.len())?;
        for frame in &self.downscaled_references {
            frame.encode(writer);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let downscaled_frame = get_option_object(reader)?;
        let subresource = reader.u64()?;
        let count = reader.count()?;
        let mut downscaled_references = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            downscaled_references.push(VideoEncoderReferenceFrame::decode(reader)?);
        }
        Ok(Self {
            downscaled_frame,
            subresource,
            downscaled_references,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderPictureControl {
    pub intra_refresh_frame_index: u32,
    pub flags: u32,
    pub data: VideoEncoderPictureData,
    pub reference_frames: Vec<VideoEncoderReferenceFrame>,
}

impl VideoEncoderPictureControl {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.intra_refresh_frame_index);
        writer.u32(self.flags);
        self.data.encode(writer)?;
        writer.count(self.reference_frames.len())?;
        for frame in &self.reference_frames {
            frame.encode(writer);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let intra_refresh_frame_index = reader.u32()?;
        let flags = reader.u32()?;
        let data = VideoEncoderPictureData::decode(reader)?;
        let count = reader.count()?;
        let mut reference_frames = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            reference_frames.push(VideoEncoderReferenceFrame::decode(reader)?);
        }
        Ok(Self {
            intra_refresh_frame_index,
            flags,
            data,
            reference_frames,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderPictureControl1 {
    pub intra_refresh_frame_index: u32,
    pub flags: u32,
    pub data: VideoEncoderPictureData,
    pub reference_frames: Vec<VideoEncoderReferenceFrame>,
    pub motion_vectors: Option<VideoEncoderFrameMotionVectors>,
    pub dirty_regions: Option<VideoEncoderDirtyRegions>,
    pub quantization_texture_map: Option<ObjectId>,
    pub frame_analysis: Option<VideoEncoderFrameAnalysis>,
}

impl VideoEncoderPictureControl1 {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.intra_refresh_frame_index);
        writer.u32(self.flags);
        self.data.encode(writer)?;
        writer.count(self.reference_frames.len())?;
        for frame in &self.reference_frames {
            frame.encode(writer);
        }
        match &self.motion_vectors {
            Some(motion_vectors) => {
                writer.bool(true);
                motion_vectors.encode(writer)?;
            }
            None => writer.bool(false),
        }
        match &self.dirty_regions {
            Some(dirty_regions) => {
                writer.bool(true);
                dirty_regions.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_option_object(writer, self.quantization_texture_map);
        match &self.frame_analysis {
            Some(frame_analysis) => {
                writer.bool(true);
                frame_analysis.encode(writer)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let intra_refresh_frame_index = reader.u32()?;
        let flags = reader.u32()?;
        let data = VideoEncoderPictureData::decode(reader)?;
        let count = reader.count()?;
        let mut reference_frames = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            reference_frames.push(VideoEncoderReferenceFrame::decode(reader)?);
        }
        let motion_vectors = if reader.bool()? {
            Some(VideoEncoderFrameMotionVectors::decode(reader)?)
        } else {
            None
        };
        let dirty_regions = if reader.bool()? {
            Some(VideoEncoderDirtyRegions::decode(reader)?)
        } else {
            None
        };
        let quantization_texture_map = get_option_object(reader)?;
        let frame_analysis = if reader.bool()? {
            Some(VideoEncoderFrameAnalysis::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            intra_refresh_frame_index,
            flags,
            data,
            reference_frames,
            motion_vectors,
            dirty_regions,
            quantization_texture_map,
            frame_analysis,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderInputArguments {
    pub sequence: VideoEncoderSequenceControl,
    pub picture: VideoEncoderPictureControl,
    pub input_frame: Option<ObjectId>,
    pub input_subresource: u32,
    pub current_frame_bitstream_metadata_size: u32,
}

impl VideoEncoderInputArguments {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.sequence.encode(writer);
        self.picture.encode(writer)?;
        put_option_object(writer, self.input_frame);
        writer.u32(self.input_subresource);
        writer.u32(self.current_frame_bitstream_metadata_size);
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let sequence = VideoEncoderSequenceControl::decode(reader)?;
        let picture = VideoEncoderPictureControl::decode(reader)?;
        let input_frame = get_option_object(reader)?;
        let input_subresource = reader.u32()?;
        let current_frame_bitstream_metadata_size = reader.u32()?;
        Ok(Self {
            sequence,
            picture,
            input_frame,
            input_subresource,
            current_frame_bitstream_metadata_size,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderInputArguments1 {
    pub sequence: VideoEncoderSequenceControl,
    pub picture: VideoEncoderPictureControl1,
    pub input_frame: Option<ObjectId>,
    pub input_subresource: u32,
    pub current_frame_bitstream_metadata_size: u32,
    pub optional_metadata: u32,
}

impl VideoEncoderInputArguments1 {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.sequence.encode(writer);
        self.picture.encode(writer)?;
        put_option_object(writer, self.input_frame);
        writer.u32(self.input_subresource);
        writer.u32(self.current_frame_bitstream_metadata_size);
        writer.u32(self.optional_metadata);
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let sequence = VideoEncoderSequenceControl::decode(reader)?;
        let picture = VideoEncoderPictureControl1::decode(reader)?;
        let input_frame = get_option_object(reader)?;
        let input_subresource = reader.u32()?;
        let current_frame_bitstream_metadata_size = reader.u32()?;
        let optional_metadata = reader.u32()?;
        Ok(Self {
            sequence,
            picture,
            input_frame,
            input_subresource,
            current_frame_bitstream_metadata_size,
            optional_metadata,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderResolveMetadataInput {
    pub codec: i32,
    pub profile: i32,
    pub input_format: u32,
    pub resolution: VideoEncoderResolution,
    pub hw_metadata: VideoEncoderMetadataBuffer,
}

impl VideoEncoderResolveMetadataInput {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.i32(self.codec);
        writer.i32(self.profile);
        writer.u32(self.input_format);
        self.resolution.encode(writer);
        self.hw_metadata.encode(writer);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            codec: reader.i32()?,
            profile: reader.i32()?,
            input_format: reader.u32()?,
            resolution: VideoEncoderResolution::decode(reader)?,
            hw_metadata: VideoEncoderMetadataBuffer::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderResolveMetadataOutput {
    pub resolved_layout: VideoEncoderMetadataBuffer,
}

impl VideoEncoderResolveMetadataOutput {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        self.resolved_layout.encode(writer);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resolved_layout: VideoEncoderMetadataBuffer::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderResolveMetadataInput1 {
    pub codec: i32,
    pub profile: i32,
    pub input_format: u32,
    pub resolution: VideoEncoderResolution,
    pub hw_metadata: VideoEncoderMetadataBuffer,
    pub optional_metadata: u32,
    pub configuration: Option<VideoEncoderCodecConfiguration>,
}

impl VideoEncoderResolveMetadataInput1 {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.i32(self.codec);
        writer.i32(self.profile);
        writer.u32(self.input_format);
        self.resolution.encode(writer);
        self.hw_metadata.encode(writer);
        writer.u32(self.optional_metadata);
        match self.configuration {
            Some(configuration) => {
                writer.bool(true);
                configuration.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let codec = reader.i32()?;
        let profile = reader.i32()?;
        let input_format = reader.u32()?;
        let resolution = VideoEncoderResolution::decode(reader)?;
        let hw_metadata = VideoEncoderMetadataBuffer::decode(reader)?;
        let optional_metadata = reader.u32()?;
        let configuration = if reader.bool()? {
            Some(VideoEncoderCodecConfiguration::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            codec,
            profile,
            input_format,
            resolution,
            hw_metadata,
            optional_metadata,
            configuration,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderResolveMetadataOutput1 {
    pub resolved_layout: VideoEncoderMetadataBuffer,
    pub output_qp_map: Option<ObjectId>,
    pub output_satd_map: Option<ObjectId>,
    pub output_bit_allocation_map: Option<ObjectId>,
    pub resolved_frame_psnr: Option<VideoEncoderMetadataBuffer>,
    pub resolved_subregions_psnr: Option<VideoEncoderMetadataBuffer>,
}

impl VideoEncoderResolveMetadataOutput1 {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        self.resolved_layout.encode(writer);
        put_option_object(writer, self.output_qp_map);
        put_option_object(writer, self.output_satd_map);
        put_option_object(writer, self.output_bit_allocation_map);
        match self.resolved_frame_psnr {
            Some(buffer) => {
                writer.bool(true);
                buffer.encode(writer);
            }
            None => writer.bool(false),
        }
        match self.resolved_subregions_psnr {
            Some(buffer) => {
                writer.bool(true);
                buffer.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let resolved_layout = VideoEncoderMetadataBuffer::decode(reader)?;
        let output_qp_map = get_option_object(reader)?;
        let output_satd_map = get_option_object(reader)?;
        let output_bit_allocation_map = get_option_object(reader)?;
        let resolved_frame_psnr = if reader.bool()? {
            Some(VideoEncoderMetadataBuffer::decode(reader)?)
        } else {
            None
        };
        let resolved_subregions_psnr = if reader.bool()? {
            Some(VideoEncoderMetadataBuffer::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            resolved_layout,
            output_qp_map,
            output_satd_map,
            output_bit_allocation_map,
            resolved_frame_psnr,
            resolved_subregions_psnr,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderInputMapSessionInfo {
    pub codec: i32,
    pub profile: i32,
    pub level: VideoEncoderLevel,
    pub input_format: u32,
    pub resolution: VideoEncoderResolution,
    pub configuration: VideoEncoderCodecConfiguration,
    pub subregion_layout_mode: i32,
    pub subregion_layout: VideoEncoderSubregionLayout,
}

impl VideoEncoderInputMapSessionInfo {
    fn encode(&self, writer: &mut Writer) {
        writer.i32(self.codec);
        writer.i32(self.profile);
        self.level.encode(writer);
        writer.u32(self.input_format);
        self.resolution.encode(writer);
        self.configuration.encode(writer);
        writer.i32(self.subregion_layout_mode);
        self.subregion_layout.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            codec: reader.i32()?,
            profile: reader.i32()?,
            level: VideoEncoderLevel::decode(reader)?,
            input_format: reader.u32()?,
            resolution: VideoEncoderResolution::decode(reader)?,
            configuration: VideoEncoderCodecConfiguration::decode(reader)?,
            subregion_layout_mode: reader.i32()?,
            subregion_layout: VideoEncoderSubregionLayout::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderMotionVectorInputMap {
    pub motion_search_mode: i32,
    pub search_deviation_limit: u32,
    pub hints_per_pixel: u32,
    pub motion_vector_maps: Vec<Option<ObjectId>>,
    pub motion_vector_map_subresources: Vec<u32>,
    pub motion_vector_maps_metadata: Vec<Option<ObjectId>>,
    pub motion_vector_maps_metadata_subresources: Vec<u32>,
    pub motion_unit_precision: i32,
    pub picture_control_configuration: Option<Box<VideoEncoderPictureData>>,
}

impl VideoEncoderMotionVectorInputMap {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.i32(self.motion_search_mode);
        writer.u32(self.search_deviation_limit);
        writer.u32(self.hints_per_pixel);
        writer.count(self.motion_vector_maps.len())?;
        for map in &self.motion_vector_maps {
            put_option_object(writer, *map);
        }
        put_u32s(writer, &self.motion_vector_map_subresources)?;
        writer.count(self.motion_vector_maps_metadata.len())?;
        for map in &self.motion_vector_maps_metadata {
            put_option_object(writer, *map);
        }
        put_u32s(writer, &self.motion_vector_maps_metadata_subresources)?;
        writer.i32(self.motion_unit_precision);
        match &self.picture_control_configuration {
            Some(configuration) => {
                writer.bool(true);
                configuration.encode(writer)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let motion_search_mode = reader.i32()?;
        let search_deviation_limit = reader.u32()?;
        let hints_per_pixel = reader.u32()?;
        let count = reader.count()?;
        let mut motion_vector_maps = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            motion_vector_maps.push(get_option_object(reader)?);
        }
        let motion_vector_map_subresources = get_u32s(reader)?;
        let count = reader.count()?;
        let mut motion_vector_maps_metadata = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            motion_vector_maps_metadata.push(get_option_object(reader)?);
        }
        let motion_vector_maps_metadata_subresources = get_u32s(reader)?;
        let motion_unit_precision = reader.i32()?;
        let picture_control_configuration = if reader.bool()? {
            Some(Box::new(VideoEncoderPictureData::decode(reader)?))
        } else {
            None
        };
        Ok(Self {
            motion_search_mode,
            search_deviation_limit,
            hints_per_pixel,
            motion_vector_maps,
            motion_vector_map_subresources,
            motion_vector_maps_metadata,
            motion_vector_maps_metadata_subresources,
            motion_unit_precision,
            picture_control_configuration,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoEncoderInputMapData {
    QuantizationMatrix {
        quantization_map: Option<ObjectId>,
    },
    DirtyRegions {
        full_frame_identical: bool,
        map_values_type: i32,
        dirty_regions_map: Option<ObjectId>,
        source_dpb_frame_reference: u32,
    },
    MotionVectors(VideoEncoderMotionVectorInputMap),
}

impl VideoEncoderInputMapData {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::QuantizationMatrix { quantization_map } => {
                writer.u8(0);
                put_option_object(writer, *quantization_map);
            }
            Self::DirtyRegions {
                full_frame_identical,
                map_values_type,
                dirty_regions_map,
                source_dpb_frame_reference,
            } => {
                writer.u8(1);
                writer.bool(*full_frame_identical);
                writer.i32(*map_values_type);
                put_option_object(writer, *dirty_regions_map);
                writer.u32(*source_dpb_frame_reference);
            }
            Self::MotionVectors(map) => {
                writer.u8(2);
                map.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::QuantizationMatrix {
                quantization_map: get_option_object(reader)?,
            },
            1 => Self::DirtyRegions {
                full_frame_identical: reader.bool()?,
                map_values_type: reader.i32()?,
                dirty_regions_map: get_option_object(reader)?,
                source_dpb_frame_reference: reader.u32()?,
            },
            2 => Self::MotionVectors(VideoEncoderMotionVectorInputMap::decode(reader)?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encoder input map data",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderResolveInputLayoutInput {
    pub session: VideoEncoderInputMapSessionInfo,
    pub data: VideoEncoderInputMapData,
}

impl VideoEncoderResolveInputLayoutInput {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.session.encode(writer);
        self.data.encode(writer)
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let session = VideoEncoderInputMapSessionInfo::decode(reader)?;
        let data = VideoEncoderInputMapData::decode(reader)?;
        Ok(Self { session, data })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderResolveInputLayoutOutput {
    pub layout_buffer: Option<ObjectId>,
}

impl VideoEncoderResolveInputLayoutOutput {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.layout_buffer);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            layout_buffer: get_option_object(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderCpuResolveBuffer {
    pub byte_size: u64,
    pub data: Vec<u8>,
}

impl VideoEncoderCpuResolveBuffer {
    pub fn new(byte_size: u64, data: Vec<u8>) -> Result<Self> {
        if data.len() as u64 != byte_size || data.len() > MAX_VIDEO_CPU_BUFFER_BYTES {
            return Err(Error::OutOfRange {
                kind: "video encoder CPU resolve buffer bytes",
                value: data.len() as u64,
                limit: MAX_VIDEO_CPU_BUFFER_BYTES as u64,
            });
        }
        Ok(Self { byte_size, data })
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        if self.data.len() as u64 != self.byte_size || self.data.len() > MAX_VIDEO_CPU_BUFFER_BYTES
        {
            return Err(Error::OutOfRange {
                kind: "video encoder CPU resolve buffer bytes",
                value: self.data.len() as u64,
                limit: MAX_VIDEO_CPU_BUFFER_BYTES as u64,
            });
        }
        writer.u64(self.byte_size);
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let byte_size = reader.u64()?;
        let data = reader.bytes()?;
        Self::new(byte_size, data)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderCpuResolveInput {
    pub resolution: VideoEncoderResolution,
    pub hw_metadata: VideoEncoderMetadataBuffer,
    pub optional_metadata: u32,
    pub configuration: VideoEncoderCodecConfiguration,
}

impl VideoEncoderCpuResolveInput {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        self.resolution.encode(writer);
        self.hw_metadata.encode(writer);
        writer.u32(self.optional_metadata);
        self.configuration.encode(writer);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resolution: VideoEncoderResolution::decode(reader)?,
            hw_metadata: VideoEncoderMetadataBuffer::decode(reader)?,
            optional_metadata: reader.u32()?,
            configuration: VideoEncoderCodecConfiguration::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderCpuResolveOutput {
    pub resolved_layout_metadata: VideoEncoderCpuResolveBuffer,
    pub output_qp_map: VideoEncoderCpuResolveBuffer,
    pub output_satd_map: VideoEncoderCpuResolveBuffer,
    pub output_bit_allocation_map: VideoEncoderCpuResolveBuffer,
    pub resolved_frame_psnr_data: VideoEncoderCpuResolveBuffer,
    pub resolved_subregions_psnr_data: VideoEncoderCpuResolveBuffer,
}

impl VideoEncoderCpuResolveOutput {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.resolved_layout_metadata.encode(writer)?;
        self.output_qp_map.encode(writer)?;
        self.output_satd_map.encode(writer)?;
        self.output_bit_allocation_map.encode(writer)?;
        self.resolved_frame_psnr_data.encode(writer)?;
        self.resolved_subregions_psnr_data.encode(writer)?;
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resolved_layout_metadata: VideoEncoderCpuResolveBuffer::decode(reader)?,
            output_qp_map: VideoEncoderCpuResolveBuffer::decode(reader)?,
            output_satd_map: VideoEncoderCpuResolveBuffer::decode(reader)?,
            output_bit_allocation_map: VideoEncoderCpuResolveBuffer::decode(reader)?,
            resolved_frame_psnr_data: VideoEncoderCpuResolveBuffer::decode(reader)?,
            resolved_subregions_psnr_data: VideoEncoderCpuResolveBuffer::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderOutputMetadataStatistics {
    pub average_qp: u64,
    pub intra_coding_units_count: u64,
    pub inter_coding_units_count: u64,
    pub skip_coding_units_count: u64,
    pub average_motion_estimation_x_direction: u64,
    pub average_motion_estimation_y_direction: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoEncoderFrameSubregionMetadata {
    pub size: u64,
    pub start_offset: u64,
    pub header_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderOutputMetadata {
    pub encode_error_flags: u64,
    pub statistics: VideoEncoderOutputMetadataStatistics,
    pub encoded_bitstream_written_bytes_count: u64,
    pub written_subregions_count: u64,
    pub subregions: Vec<VideoEncoderFrameSubregionMetadata>,
}

impl VideoEncoderOutputMetadata {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes);
        let encode_error_flags = reader.u64()?;
        let statistics = VideoEncoderOutputMetadataStatistics {
            average_qp: reader.u64()?,
            intra_coding_units_count: reader.u64()?,
            inter_coding_units_count: reader.u64()?,
            skip_coding_units_count: reader.u64()?,
            average_motion_estimation_x_direction: reader.u64()?,
            average_motion_estimation_y_direction: reader.u64()?,
        };
        let encoded_bitstream_written_bytes_count = reader.u64()?;
        let written_subregions_count = reader.u64()?;
        let count = usize::try_from(written_subregions_count).map_err(|_| Error::OutOfRange {
            kind: "video encoder output metadata subregions",
            value: written_subregions_count,
            limit: 1 << 20,
        })?;
        if count > 1 << 20 {
            return Err(Error::OutOfRange {
                kind: "video encoder output metadata subregions",
                value: written_subregions_count,
                limit: 1 << 20,
            });
        }
        let mut subregions = Vec::with_capacity(count);
        for _ in 0..count {
            subregions.push(VideoEncoderFrameSubregionMetadata {
                size: reader.u64()?,
                start_offset: reader.u64()?,
                header_size: reader.u64()?,
            });
        }
        Ok(Self {
            encode_error_flags,
            statistics,
            encoded_bitstream_written_bytes_count,
            written_subregions_count,
            subregions,
        })
    }
}

pub fn encode_encode_input(input: &VideoEncoderInputArguments, writer: &mut Writer) -> Result<()> {
    input.encode(writer)
}

pub fn decode_encode_input(reader: &mut Reader<'_>) -> Result<VideoEncoderInputArguments> {
    VideoEncoderInputArguments::decode(reader)
}

pub fn encode_encode_output(
    output: &VideoEncoderOutputArguments,
    writer: &mut Writer,
) -> Result<()> {
    output.encode(writer)
}

pub fn decode_encode_output(reader: &mut Reader<'_>) -> Result<VideoEncoderOutputArguments> {
    VideoEncoderOutputArguments::decode(reader)
}

pub fn encode_encode_input1(
    input: &VideoEncoderInputArguments1,
    writer: &mut Writer,
) -> Result<()> {
    input.encode(writer)
}

pub fn decode_encode_input1(reader: &mut Reader<'_>) -> Result<VideoEncoderInputArguments1> {
    VideoEncoderInputArguments1::decode(reader)
}

pub fn encode_encode_output1(
    output: &VideoEncoderOutputArguments1,
    writer: &mut Writer,
) -> Result<()> {
    output.encode(writer)
}

pub fn decode_encode_output1(reader: &mut Reader<'_>) -> Result<VideoEncoderOutputArguments1> {
    VideoEncoderOutputArguments1::decode(reader)
}

pub fn encode_resolve_metadata_input(
    input: &VideoEncoderResolveMetadataInput,
    writer: &mut Writer,
) {
    input.encode(writer);
}

pub fn decode_resolve_metadata_input(
    reader: &mut Reader<'_>,
) -> Result<VideoEncoderResolveMetadataInput> {
    VideoEncoderResolveMetadataInput::decode(reader)
}

pub fn encode_resolve_metadata_output(
    output: &VideoEncoderResolveMetadataOutput,
    writer: &mut Writer,
) {
    output.encode(writer);
}

pub fn decode_resolve_metadata_output(
    reader: &mut Reader<'_>,
) -> Result<VideoEncoderResolveMetadataOutput> {
    VideoEncoderResolveMetadataOutput::decode(reader)
}

pub fn encode_resolve_metadata_input1(
    input: &VideoEncoderResolveMetadataInput1,
    writer: &mut Writer,
) {
    input.encode(writer);
}

pub fn decode_resolve_metadata_input1(
    reader: &mut Reader<'_>,
) -> Result<VideoEncoderResolveMetadataInput1> {
    VideoEncoderResolveMetadataInput1::decode(reader)
}

pub fn encode_resolve_metadata_output1(
    output: &VideoEncoderResolveMetadataOutput1,
    writer: &mut Writer,
) {
    output.encode(writer);
}

pub fn decode_resolve_metadata_output1(
    reader: &mut Reader<'_>,
) -> Result<VideoEncoderResolveMetadataOutput1> {
    VideoEncoderResolveMetadataOutput1::decode(reader)
}

pub fn encode_resolve_input_layout_input(
    input: &VideoEncoderResolveInputLayoutInput,
    writer: &mut Writer,
) -> Result<()> {
    input.encode(writer)
}

pub fn decode_resolve_input_layout_input(
    reader: &mut Reader<'_>,
) -> Result<VideoEncoderResolveInputLayoutInput> {
    VideoEncoderResolveInputLayoutInput::decode(reader)
}

pub fn encode_resolve_input_layout_output(
    output: &VideoEncoderResolveInputLayoutOutput,
    writer: &mut Writer,
) {
    output.encode(writer);
}

pub fn decode_resolve_input_layout_output(
    reader: &mut Reader<'_>,
) -> Result<VideoEncoderResolveInputLayoutOutput> {
    VideoEncoderResolveInputLayoutOutput::decode(reader)
}

pub fn encode_cpu_resolve_input(input: &VideoEncoderCpuResolveInput, writer: &mut Writer) {
    input.encode(writer);
}

pub fn decode_cpu_resolve_input(reader: &mut Reader<'_>) -> Result<VideoEncoderCpuResolveInput> {
    VideoEncoderCpuResolveInput::decode(reader)
}

pub fn encode_cpu_resolve_output(
    output: &VideoEncoderCpuResolveOutput,
    writer: &mut Writer,
) -> Result<()> {
    output.encode(writer)
}

pub fn decode_cpu_resolve_output(reader: &mut Reader<'_>) -> Result<VideoEncoderCpuResolveOutput> {
    VideoEncoderCpuResolveOutput::decode(reader)
}
