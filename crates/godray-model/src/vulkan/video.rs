use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_bytes, get_option_u32, get_vec, put_bytes, put_option_u32, put_vec};
use crate::error::{Error, Result};

pub const MAX_STD_BLOB_BYTES: usize = 64 << 20;
pub const MAX_STD_BLOB_DEPTH: usize = 16;

pub const MAX_VIDEO_AV1_REFERENCES: usize = 7;
pub const MAX_VIDEO_VP9_REFERENCES: usize = 3;

pub const STRUCTURE_TYPE_VIDEO_DECODE_VP9_PROFILE_INFO_KHR: i32 = 1_000_514_003;
pub const STRUCTURE_TYPE_VIDEO_DECODE_VP9_PICTURE_INFO_KHR: i32 = 1_000_514_002;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PROFILE_INFO_KHR: i32 = 1_000_513_005;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_CREATE_INFO_KHR: i32 = 1_000_513_009;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_SESSION_PARAMETERS_CREATE_INFO_KHR: i32 = 1_000_513_001;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PICTURE_INFO_KHR: i32 = 1_000_513_002;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_DPB_SLOT_INFO_KHR: i32 = 1_000_513_003;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_INFO_KHR: i32 = 1_000_513_006;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_RATE_CONTROL_LAYER_INFO_KHR: i32 = 1_000_513_007;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_AV1_GOP_REMAINING_FRAME_INFO_KHR: i32 = 1_000_513_010;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_SESSION_CREATE_INFO_NV: i32 =
    1_000_715_005;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_INFO_NV: i32 = 1_000_715_003;
pub const STRUCTURE_TYPE_VIDEO_DECODE_H264_INLINE_SESSION_PARAMETERS_INFO_KHR: i32 = 1_000_586_001;
pub const STRUCTURE_TYPE_VIDEO_DECODE_H265_INLINE_SESSION_PARAMETERS_INFO_KHR: i32 = 1_000_586_002;
pub const STRUCTURE_TYPE_VIDEO_DECODE_AV1_INLINE_SESSION_PARAMETERS_INFO_KHR: i32 = 1_000_586_003;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_INTRA_REFRESH_INFO_KHR: i32 = 1_000_552_002;
pub const STRUCTURE_TYPE_VIDEO_REFERENCE_INTRA_REFRESH_INFO_KHR: i32 = 1_000_552_003;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_QUANTIZATION_MAP_INFO_KHR: i32 = 1_000_553_002;
pub const STRUCTURE_TYPE_VIDEO_ENCODE_RATE_LIMITED_QUANTIZATION_MAP_INFO_NV: i32 = 1_000_717_002;

pub const VIDEO_SESSION_CREATE_ALLOW_ENCODE_DOWNSAMPLED_PICTURES_BIT_NV: u32 = 0x0000_0080;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StdPointer {
    pub offset: u32,
    pub target: Option<Box<StdBlob>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StdBlob {
    pub stride: u32,
    pub count: u32,
    pub data: Vec<u8>,
    pub pointers: Vec<StdPointer>,
}

impl StdBlob {
    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    pub fn deep_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>() as u64)
            .saturating_add(self.data.capacity() as u64)
            .saturating_add(
                (self.pointers.capacity() as u64)
                    .saturating_mul(std::mem::size_of::<StdPointer>() as u64),
            )
            .saturating_add(
                self.pointers
                    .iter()
                    .filter_map(|pointer| pointer.target.as_deref())
                    .fold(0u64, |total, target| {
                        total.saturating_add(target.deep_bytes())
                    }),
            )
    }

    pub fn encode(&self, writer: &mut Writer, depth: usize) -> Result<()> {
        if depth >= MAX_STD_BLOB_DEPTH {
            return Err(Error::OutOfRange {
                kind: "video standard structure nesting",
                value: depth as u64,
                limit: MAX_STD_BLOB_DEPTH as u64,
            });
        }
        writer.u32(self.stride);
        writer.u32(self.count);
        put_bytes(writer, &self.data)?;
        writer.count(self.pointers.len())?;
        for pointer in &self.pointers {
            writer.u32(pointer.offset);
            match &pointer.target {
                Some(target) => {
                    writer.bool(true);
                    target.encode(writer, depth + 1)?;
                }
                None => writer.bool(false),
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>, depth: usize) -> Result<Self> {
        if depth >= MAX_STD_BLOB_DEPTH {
            return Err(Error::OutOfRange {
                kind: "video standard structure nesting",
                value: depth as u64,
                limit: MAX_STD_BLOB_DEPTH as u64,
            });
        }
        let stride = reader.u32()?;
        let count = reader.u32()?;
        if stride == 0 || count == 0 {
            return Err(Error::OutOfRange {
                kind: "video standard structure size",
                value: u64::from(stride.min(count)),
                limit: 1,
            });
        }
        let expected = (stride as usize)
            .checked_mul(count as usize)
            .filter(|size| *size <= MAX_STD_BLOB_BYTES)
            .ok_or(Error::OutOfRange {
                kind: "video standard structure bytes",
                value: (stride as u64).saturating_mul(count as u64),
                limit: MAX_STD_BLOB_BYTES as u64,
            })?;
        let data = get_bytes(reader)?;
        if data.len() != expected {
            return Err(Error::OutOfRange {
                kind: "video standard structure bytes",
                value: data.len() as u64,
                limit: expected as u64,
            });
        }
        let pointer_count = reader.count()?;
        let mut pointers = Vec::with_capacity(pointer_count.min(1 << 12));
        for _ in 0..pointer_count {
            let offset = reader.u32()?;
            let end = usize::try_from(offset)
                .ok()
                .and_then(|start| start.checked_add(8))
                .filter(|end| offset % 8 == 0 && *end <= data.len())
                .ok_or(Error::OutOfRange {
                    kind: "video standard structure pointer offset",
                    value: u64::from(offset),
                    limit: data.len() as u64,
                })?;
            let _ = end;
            let target = if reader.bool()? {
                Some(Box::new(StdBlob::decode(reader, depth + 1)?))
            } else {
                None
            };
            pointers.push(StdPointer { offset, target });
        }
        Ok(Self {
            stride,
            count,
            data,
            pointers,
        })
    }
}

fn put_std(writer: &mut Writer, value: &StdBlob) -> Result<()> {
    value.encode(writer, 0)
}

fn get_std(reader: &mut Reader<'_>) -> Result<StdBlob> {
    StdBlob::decode(reader, 0)
}

fn put_option_std(writer: &mut Writer, value: Option<&StdBlob>) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            value.encode(writer, 0)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_option_std(reader: &mut Reader<'_>) -> Result<Option<StdBlob>> {
    if reader.bool()? {
        Ok(Some(StdBlob::decode(reader, 0)?))
    } else {
        Ok(None)
    }
}

fn put_blob_array(writer: &mut Writer, value: Option<&StdBlob>) -> Result<()> {
    put_option_std(writer, value)
}

fn get_blob_array(reader: &mut Reader<'_>) -> Result<Option<StdBlob>> {
    get_option_std(reader)
}

pub fn encode_std_blob(writer: &mut Writer, value: &StdBlob) -> Result<()> {
    put_std(writer, value)
}

pub fn decode_std_blob(reader: &mut Reader<'_>) -> Result<StdBlob> {
    get_std(reader)
}

pub fn encode_optional_std_blob(writer: &mut Writer, value: Option<&StdBlob>) -> Result<()> {
    put_option_std(writer, value)
}

pub fn decode_optional_std_blob(reader: &mut Reader<'_>) -> Result<Option<StdBlob>> {
    get_option_std(reader)
}

pub fn encode_std_array(writer: &mut Writer, value: Option<&StdBlob>) -> Result<()> {
    put_blob_array(writer, value)
}

pub fn decode_std_array(reader: &mut Reader<'_>) -> Result<Option<StdBlob>> {
    get_blob_array(reader)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoCodecProfile {
    DecodeH264 {
        profile_idc: u32,
        picture_layout: u32,
    },
    DecodeH265 {
        profile_idc: u32,
    },
    DecodeAv1 {
        profile: u32,
        film_grain_support: bool,
    },
    DecodeVp9 {
        profile: u32,
    },
    EncodeH264 {
        profile_idc: u32,
    },
    EncodeH265 {
        profile_idc: u32,
    },
    EncodeAv1 {
        profile: u32,
    },
}

impl VideoCodecProfile {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::DecodeH264 {
                profile_idc,
                picture_layout,
            } => {
                writer.u8(0);
                writer.u32(*profile_idc);
                writer.u32(*picture_layout);
            }
            Self::DecodeH265 { profile_idc } => {
                writer.u8(1);
                writer.u32(*profile_idc);
            }
            Self::DecodeAv1 {
                profile,
                film_grain_support,
            } => {
                writer.u8(2);
                writer.u32(*profile);
                writer.bool(*film_grain_support);
            }
            Self::DecodeVp9 { profile } => {
                writer.u8(3);
                writer.u32(*profile);
            }
            Self::EncodeH264 { profile_idc } => {
                writer.u8(4);
                writer.u32(*profile_idc);
            }
            Self::EncodeH265 { profile_idc } => {
                writer.u8(5);
                writer.u32(*profile_idc);
            }
            Self::EncodeAv1 { profile } => {
                writer.u8(6);
                writer.u32(*profile);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::DecodeH264 {
                profile_idc: reader.u32()?,
                picture_layout: reader.u32()?,
            },
            1 => Self::DecodeH265 {
                profile_idc: reader.u32()?,
            },
            2 => Self::DecodeAv1 {
                profile: reader.u32()?,
                film_grain_support: reader.bool()?,
            },
            3 => Self::DecodeVp9 {
                profile: reader.u32()?,
            },
            4 => Self::EncodeH264 {
                profile_idc: reader.u32()?,
            },
            5 => Self::EncodeH265 {
                profile_idc: reader.u32()?,
            },
            6 => Self::EncodeAv1 {
                profile: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video codec profile",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoProfileUsage {
    Decode {
        usage_hints: u32,
    },
    Encode {
        usage_hints: u32,
        content_hints: u32,
        tuning_mode: u32,
    },
}

impl VideoProfileUsage {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Decode { usage_hints } => {
                writer.u8(0);
                writer.u32(usage_hints);
            }
            Self::Encode {
                usage_hints,
                content_hints,
                tuning_mode,
            } => {
                writer.u8(1);
                writer.u32(usage_hints);
                writer.u32(content_hints);
                writer.u32(tuning_mode);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Decode {
                usage_hints: reader.u32()?,
            },
            1 => Self::Encode {
                usage_hints: reader.u32()?,
                content_hints: reader.u32()?,
                tuning_mode: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video profile usage",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoProfile {
    pub codec_operation: u32,
    pub chroma_subsampling: u32,
    pub luma_bit_depth: u32,
    pub chroma_bit_depth: u32,
    pub codec: VideoCodecProfile,
    pub usage: Option<VideoProfileUsage>,
    pub rgb_conversion: Option<bool>,
}

impl VideoProfile {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.codec_operation);
        writer.u32(self.chroma_subsampling);
        writer.u32(self.luma_bit_depth);
        writer.u32(self.chroma_bit_depth);
        self.codec.encode(writer);
        match &self.usage {
            Some(usage) => {
                writer.bool(true);
                usage.encode(writer);
            }
            None => writer.bool(false),
        }
        match self.rgb_conversion {
            Some(value) => {
                writer.bool(true);
                writer.bool(value);
            }
            None => writer.bool(false),
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            codec_operation: reader.u32()?,
            chroma_subsampling: reader.u32()?,
            luma_bit_depth: reader.u32()?,
            chroma_bit_depth: reader.u32()?,
            codec: VideoCodecProfile::decode(reader)?,
            usage: if reader.bool()? {
                Some(VideoProfileUsage::decode(reader)?)
            } else {
                None
            },
            rgb_conversion: if reader.bool()? {
                Some(reader.bool()?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoStdHeader {
    pub name: String,
    pub spec_version: u32,
}

impl VideoStdHeader {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.spec_version);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            spec_version: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoLevel {
    pub use_max_level: bool,
    pub max_level: u32,
}

impl VideoLevel {
    fn encode(self, writer: &mut Writer) {
        writer.bool(self.use_max_level);
        writer.u32(self.max_level);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            use_max_level: reader.bool()?,
            max_level: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoRgbConversion {
    pub model: u32,
    pub range: u32,
    pub x_chroma_offset: u32,
    pub y_chroma_offset: u32,
}

impl VideoRgbConversion {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.model);
        writer.u32(self.range);
        writer.u32(self.x_chroma_offset);
        writer.u32(self.y_chroma_offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            model: reader.u32()?,
            range: reader.u32()?,
            x_chroma_offset: reader.u32()?,
            y_chroma_offset: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoSession {
    pub queue_family_index: u32,
    pub flags: u32,
    pub profile: VideoProfile,
    pub picture_format: u32,
    pub max_coded_extent: [u32; 2],
    pub reference_picture_format: u32,
    pub max_dpb_slots: u32,
    pub max_active_reference_pictures: u32,
    pub std_header: Option<VideoStdHeader>,
    pub encode_h264: Option<VideoLevel>,
    pub encode_h265: Option<VideoLevel>,
    pub encode_av1: Option<VideoLevel>,
    pub intra_refresh_mode: Option<u32>,
    pub rgb_conversion: Option<VideoRgbConversion>,
    pub downsample_factors: Option<u32>,
}

impl VideoSession {
    pub fn deep_bytes(&self) -> u64 {
        std::mem::size_of::<Self>() as u64
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.queue_family_index);
        writer.u32(self.flags);
        self.profile.encode(writer);
        writer.u32(self.picture_format);
        writer.u32(self.max_coded_extent[0]);
        writer.u32(self.max_coded_extent[1]);
        writer.u32(self.reference_picture_format);
        writer.u32(self.max_dpb_slots);
        writer.u32(self.max_active_reference_pictures);
        match &self.std_header {
            Some(header) => {
                writer.bool(true);
                header.encode(writer)?;
            }
            None => writer.bool(false),
        }
        for level in [&self.encode_h264, &self.encode_h265, &self.encode_av1] {
            match level {
                Some(level) => {
                    writer.bool(true);
                    level.encode(writer);
                }
                None => writer.bool(false),
            }
        }
        put_option_u32(writer, self.intra_refresh_mode);
        match self.rgb_conversion {
            Some(value) => {
                writer.bool(true);
                value.encode(writer);
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.downsample_factors);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let queue_family_index = reader.u32()?;
        let flags = reader.u32()?;
        let profile = VideoProfile::decode(reader)?;
        let picture_format = reader.u32()?;
        let max_coded_extent = [reader.u32()?, reader.u32()?];
        let reference_picture_format = reader.u32()?;
        let max_dpb_slots = reader.u32()?;
        let max_active_reference_pictures = reader.u32()?;
        let std_header = if reader.bool()? {
            Some(VideoStdHeader::decode(reader)?)
        } else {
            None
        };
        let encode_h264 = if reader.bool()? {
            Some(VideoLevel::decode(reader)?)
        } else {
            None
        };
        let encode_h265 = if reader.bool()? {
            Some(VideoLevel::decode(reader)?)
        } else {
            None
        };
        let encode_av1 = if reader.bool()? {
            Some(VideoLevel::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            queue_family_index,
            flags,
            profile,
            picture_format,
            max_coded_extent,
            reference_picture_format,
            max_dpb_slots,
            max_active_reference_pictures,
            std_header,
            encode_h264,
            encode_h265,
            encode_av1,
            intra_refresh_mode: get_option_u32(reader)?,
            rgb_conversion: if reader.bool()? {
                Some(VideoRgbConversion::decode(reader)?)
            } else {
                None
            },
            downsample_factors: get_option_u32(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VideoH264ParametersAdd {
    pub sps: Option<StdBlob>,
    pub pps: Option<StdBlob>,
}

impl VideoH264ParametersAdd {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_blob_array(writer, self.sps.as_ref())?;
        put_blob_array(writer, self.pps.as_ref())?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sps: get_blob_array(reader)?,
            pps: get_blob_array(reader)?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.sps.is_none() && self.pps.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoH264ParametersCreate {
    pub max_sps_count: u32,
    pub max_pps_count: u32,
    pub add: VideoH264ParametersAdd,
}

impl VideoH264ParametersCreate {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.max_sps_count);
        writer.u32(self.max_pps_count);
        match self.add.is_empty() {
            true => writer.bool(false),
            false => {
                writer.bool(true);
                self.add.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let max_sps_count = reader.u32()?;
        let max_pps_count = reader.u32()?;
        let add = if reader.bool()? {
            VideoH264ParametersAdd::decode(reader)?
        } else {
            VideoH264ParametersAdd::default()
        };
        Ok(Self {
            max_sps_count,
            max_pps_count,
            add,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VideoH265ParametersAdd {
    pub vps: Option<StdBlob>,
    pub sps: Option<StdBlob>,
    pub pps: Option<StdBlob>,
}

impl VideoH265ParametersAdd {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_blob_array(writer, self.vps.as_ref())?;
        put_blob_array(writer, self.sps.as_ref())?;
        put_blob_array(writer, self.pps.as_ref())?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            vps: get_blob_array(reader)?,
            sps: get_blob_array(reader)?,
            pps: get_blob_array(reader)?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.vps.is_none() && self.sps.is_none() && self.pps.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoH265ParametersCreate {
    pub max_vps_count: u32,
    pub max_sps_count: u32,
    pub max_pps_count: u32,
    pub add: VideoH265ParametersAdd,
}

impl VideoH265ParametersCreate {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.max_vps_count);
        writer.u32(self.max_sps_count);
        writer.u32(self.max_pps_count);
        match self.add.is_empty() {
            true => writer.bool(false),
            false => {
                writer.bool(true);
                self.add.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let max_vps_count = reader.u32()?;
        let max_sps_count = reader.u32()?;
        let max_pps_count = reader.u32()?;
        let add = if reader.bool()? {
            VideoH265ParametersAdd::decode(reader)?
        } else {
            VideoH265ParametersAdd::default()
        };
        Ok(Self {
            max_vps_count,
            max_sps_count,
            max_pps_count,
            add,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VideoAv1Dictionary {
    pub sequence_header: Option<StdBlob>,
    pub decoder_model: Option<StdBlob>,
    pub operating_points: Option<StdBlob>,
}

impl VideoAv1Dictionary {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_std(writer, self.sequence_header.as_ref())?;
        put_option_std(writer, self.decoder_model.as_ref())?;
        put_option_std(writer, self.operating_points.as_ref())?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence_header: get_option_std(reader)?,
            decoder_model: get_option_std(reader)?,
            operating_points: get_option_std(reader)?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.sequence_header.is_none()
            && self.decoder_model.is_none()
            && self.operating_points.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoSessionParameters {
    pub session: ObjectId,
    pub template: Option<ObjectId>,
    pub flags: u32,
    pub quality_level: Option<u32>,
    pub quantization_map_texel_size: Option<[u32; 2]>,
    pub decode_h264: Option<VideoH264ParametersCreate>,
    pub decode_h265: Option<VideoH265ParametersCreate>,
    pub decode_av1: Option<VideoAv1Dictionary>,
    pub encode_h264: Option<VideoH264ParametersCreate>,
    pub encode_h265: Option<VideoH265ParametersCreate>,
    pub encode_av1: Option<VideoAv1Dictionary>,
}

impl VideoSessionParameters {
    pub fn deep_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>() as u64).saturating_add(
            [
                self.decode_h264
                    .as_ref()
                    .and_then(|parameters| parameters.add.sps.as_ref()),
                self.decode_h264
                    .as_ref()
                    .and_then(|parameters| parameters.add.pps.as_ref()),
                self.encode_h264
                    .as_ref()
                    .and_then(|parameters| parameters.add.sps.as_ref()),
                self.encode_h264
                    .as_ref()
                    .and_then(|parameters| parameters.add.pps.as_ref()),
                self.decode_h265
                    .as_ref()
                    .and_then(|parameters| parameters.add.vps.as_ref()),
                self.decode_h265
                    .as_ref()
                    .and_then(|parameters| parameters.add.sps.as_ref()),
                self.decode_h265
                    .as_ref()
                    .and_then(|parameters| parameters.add.pps.as_ref()),
                self.encode_h265
                    .as_ref()
                    .and_then(|parameters| parameters.add.vps.as_ref()),
                self.encode_h265
                    .as_ref()
                    .and_then(|parameters| parameters.add.sps.as_ref()),
                self.encode_h265
                    .as_ref()
                    .and_then(|parameters| parameters.add.pps.as_ref()),
                self.decode_av1
                    .as_ref()
                    .and_then(|parameters| parameters.sequence_header.as_ref()),
                self.decode_av1
                    .as_ref()
                    .and_then(|parameters| parameters.decoder_model.as_ref()),
                self.decode_av1
                    .as_ref()
                    .and_then(|parameters| parameters.operating_points.as_ref()),
                self.encode_av1
                    .as_ref()
                    .and_then(|parameters| parameters.sequence_header.as_ref()),
                self.encode_av1
                    .as_ref()
                    .and_then(|parameters| parameters.decoder_model.as_ref()),
                self.encode_av1
                    .as_ref()
                    .and_then(|parameters| parameters.operating_points.as_ref()),
            ]
            .into_iter()
            .flatten()
            .fold(0u64, |total, blob| total.saturating_add(blob.deep_bytes())),
        )
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.session.raw());
        put_option_u32(writer, self.template.map(ObjectId::raw));
        writer.u32(self.flags);
        put_option_u32(writer, self.quality_level);
        match self.quantization_map_texel_size {
            Some(extent) => {
                writer.bool(true);
                writer.u32(extent[0]);
                writer.u32(extent[1]);
            }
            None => writer.bool(false),
        }
        for parameters in [&self.decode_h264, &self.encode_h264] {
            match parameters {
                Some(parameters) => {
                    writer.bool(true);
                    parameters.encode(writer)?;
                }
                None => writer.bool(false),
            }
        }
        for parameters in [&self.decode_h265, &self.encode_h265] {
            match parameters {
                Some(parameters) => {
                    writer.bool(true);
                    parameters.encode(writer)?;
                }
                None => writer.bool(false),
            }
        }
        for parameters in [&self.decode_av1, &self.encode_av1] {
            match parameters {
                Some(parameters) => {
                    writer.bool(true);
                    parameters.encode(writer)?;
                }
                None => writer.bool(false),
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let session = crate::vulkan::command::read_object(reader)?;
        let template = get_option_u32(reader)?.map(|raw| {
            let id = ObjectId::from_raw(raw);
            crate::vulkan::command::note_object(id);
            id
        });
        let flags = reader.u32()?;
        let quality_level = get_option_u32(reader)?;
        let quantization_map_texel_size = if reader.bool()? {
            Some([reader.u32()?, reader.u32()?])
        } else {
            None
        };
        let decode_h264 = if reader.bool()? {
            Some(VideoH264ParametersCreate::decode(reader)?)
        } else {
            None
        };
        let encode_h264 = if reader.bool()? {
            Some(VideoH264ParametersCreate::decode(reader)?)
        } else {
            None
        };
        let decode_h265 = if reader.bool()? {
            Some(VideoH265ParametersCreate::decode(reader)?)
        } else {
            None
        };
        let encode_h265 = if reader.bool()? {
            Some(VideoH265ParametersCreate::decode(reader)?)
        } else {
            None
        };
        let decode_av1 = if reader.bool()? {
            Some(VideoAv1Dictionary::decode(reader)?)
        } else {
            None
        };
        let encode_av1 = if reader.bool()? {
            Some(VideoAv1Dictionary::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            session,
            template,
            flags,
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
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VideoSessionParametersUpdate {
    pub update_sequence_count: u32,
    pub decode_h264: Option<VideoH264ParametersAdd>,
    pub decode_h265: Option<VideoH265ParametersAdd>,
    pub encode_h264: Option<VideoH264ParametersAdd>,
    pub encode_h265: Option<VideoH265ParametersAdd>,
}

impl VideoSessionParametersUpdate {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.update_sequence_count);
        for add in [&self.decode_h264, &self.encode_h264] {
            match add {
                Some(add) => {
                    writer.bool(true);
                    add.encode(writer)?;
                }
                None => writer.bool(false),
            }
        }
        for add in [&self.decode_h265, &self.encode_h265] {
            match add {
                Some(add) => {
                    writer.bool(true);
                    add.encode(writer)?;
                }
                None => writer.bool(false),
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let update_sequence_count = reader.u32()?;
        let decode_h264 = if reader.bool()? {
            Some(VideoH264ParametersAdd::decode(reader)?)
        } else {
            None
        };
        let encode_h264 = if reader.bool()? {
            Some(VideoH264ParametersAdd::decode(reader)?)
        } else {
            None
        };
        let decode_h265 = if reader.bool()? {
            Some(VideoH265ParametersAdd::decode(reader)?)
        } else {
            None
        };
        let encode_h265 = if reader.bool()? {
            Some(VideoH265ParametersAdd::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            update_sequence_count,
            decode_h264,
            decode_h265,
            encode_h264,
            encode_h265,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoPictureResource {
    pub coded_offset: [i32; 2],
    pub coded_extent: [u32; 2],
    pub base_array_layer: u32,
    pub image_view: ObjectId,
}

impl VideoPictureResource {
    pub fn encode(&self, writer: &mut Writer) {
        writer.i32(self.coded_offset[0]);
        writer.i32(self.coded_offset[1]);
        writer.u32(self.coded_extent[0]);
        writer.u32(self.coded_extent[1]);
        writer.u32(self.base_array_layer);
        writer.u32(self.image_view.raw());
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            coded_offset: [reader.i32()?, reader.i32()?],
            coded_extent: [reader.u32()?, reader.u32()?],
            base_array_layer: reader.u32()?,
            image_view: crate::vulkan::command::read_object(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoDpbSlot {
    DecodeH264(StdBlob),
    DecodeH265(StdBlob),
    DecodeAv1(StdBlob),
    EncodeH264(StdBlob),
    EncodeH265(StdBlob),
    EncodeAv1(StdBlob),
}

impl VideoDpbSlot {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::DecodeH264(blob) => {
                writer.u8(0);
                put_std(writer, blob)
            }
            Self::DecodeH265(blob) => {
                writer.u8(1);
                put_std(writer, blob)
            }
            Self::DecodeAv1(blob) => {
                writer.u8(2);
                put_std(writer, blob)
            }
            Self::EncodeH264(blob) => {
                writer.u8(3);
                put_std(writer, blob)
            }
            Self::EncodeH265(blob) => {
                writer.u8(4);
                put_std(writer, blob)
            }
            Self::EncodeAv1(blob) => {
                writer.u8(5);
                put_std(writer, blob)
            }
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::DecodeH264(get_std(reader)?),
            1 => Self::DecodeH265(get_std(reader)?),
            2 => Self::DecodeAv1(get_std(reader)?),
            3 => Self::EncodeH264(get_std(reader)?),
            4 => Self::EncodeH265(get_std(reader)?),
            5 => Self::EncodeAv1(get_std(reader)?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "video dpb slot",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoReferenceSlot {
    pub slot_index: i32,
    pub picture: Option<VideoPictureResource>,
    pub codec: Option<VideoDpbSlot>,
    pub dirty_intra_refresh_regions: Option<u32>,
}

impl VideoReferenceSlot {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.i32(self.slot_index);
        match &self.picture {
            Some(picture) => {
                writer.bool(true);
                picture.encode(writer);
            }
            None => writer.bool(false),
        }
        match &self.codec {
            Some(codec) => {
                writer.bool(true);
                codec.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.dirty_intra_refresh_regions);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let slot_index = reader.i32()?;
        let picture = if reader.bool()? {
            Some(VideoPictureResource::decode(reader)?)
        } else {
            None
        };
        let codec = if reader.bool()? {
            Some(VideoDpbSlot::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            slot_index,
            picture,
            codec,
            dirty_intra_refresh_regions: get_option_u32(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoInlineQuery {
    pub query_pool: ObjectId,
    pub first_query: u32,
    pub query_count: u32,
}

impl VideoInlineQuery {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.query_pool.raw());
        writer.u32(self.first_query);
        writer.u32(self.query_count);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            query_pool: crate::vulkan::command::read_object(reader)?,
            first_query: reader.u32()?,
            query_count: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoQp {
    pub qp_i: i32,
    pub qp_p: i32,
    pub qp_b: i32,
}

impl VideoQp {
    const fn from_bounds(qp_i: i32, qp_p: i32, qp_b: i32) -> Self {
        Self { qp_i, qp_p, qp_b }
    }

    fn encode(self, writer: &mut Writer) {
        writer.i32(self.qp_i);
        writer.i32(self.qp_p);
        writer.i32(self.qp_b);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            qp_i: reader.i32()?,
            qp_p: reader.i32()?,
            qp_b: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoFrameSize {
    pub frame_i: u32,
    pub frame_p: u32,
    pub frame_b: u32,
}

impl VideoFrameSize {
    const fn from_bounds(frame_i: u32, frame_p: u32, frame_b: u32) -> Self {
        Self {
            frame_i,
            frame_p,
            frame_b,
        }
    }

    fn encode(self, writer: &mut Writer) {
        writer.u32(self.frame_i);
        writer.u32(self.frame_p);
        writer.u32(self.frame_b);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            frame_i: reader.u32()?,
            frame_p: reader.u32()?,
            frame_b: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoRateControlLayerBounds {
    pub use_min: bool,
    pub min_i: i32,
    pub min_p: i32,
    pub min_b: i32,
    pub use_max: bool,
    pub max_i: i32,
    pub max_p: i32,
    pub max_b: i32,
    pub use_max_frame_size: bool,
    pub frame_i: u32,
    pub frame_p: u32,
    pub frame_b: u32,
}

impl VideoRateControlLayerBounds {
    fn encode(self, writer: &mut Writer) {
        writer.bool(self.use_min);
        VideoQp::from_bounds(self.min_i, self.min_p, self.min_b).encode(writer);
        writer.bool(self.use_max);
        VideoQp::from_bounds(self.max_i, self.max_p, self.max_b).encode(writer);
        writer.bool(self.use_max_frame_size);
        VideoFrameSize::from_bounds(self.frame_i, self.frame_p, self.frame_b).encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let use_min = reader.bool()?;
        let min = VideoQp::decode(reader)?;
        let use_max = reader.bool()?;
        let max = VideoQp::decode(reader)?;
        let use_max_frame_size = reader.bool()?;
        let frame = VideoFrameSize::decode(reader)?;
        Ok(Self {
            use_min,
            min_i: min.qp_i,
            min_p: min.qp_p,
            min_b: min.qp_b,
            use_max,
            max_i: max.qp_i,
            max_p: max.qp_p,
            max_b: max.qp_b,
            use_max_frame_size,
            frame_i: frame.frame_i,
            frame_p: frame.frame_p,
            frame_b: frame.frame_b,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoRateControlLayerCodec {
    H264(VideoRateControlLayerBounds),
    H265(VideoRateControlLayerBounds),
    Av1(VideoRateControlLayerBounds),
}

impl VideoRateControlLayerCodec {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::H264(bounds) => {
                writer.u8(0);
                bounds.encode(writer);
            }
            Self::H265(bounds) => {
                writer.u8(1);
                bounds.encode(writer);
            }
            Self::Av1(bounds) => {
                writer.u8(2);
                bounds.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264(VideoRateControlLayerBounds::decode(reader)?),
            1 => Self::H265(VideoRateControlLayerBounds::decode(reader)?),
            2 => Self::Av1(VideoRateControlLayerBounds::decode(reader)?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "video rate control layer codec",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoRateControlLayer {
    pub average_bitrate: u64,
    pub max_bitrate: u64,
    pub frame_rate_numerator: u32,
    pub frame_rate_denominator: u32,
    pub codec: Option<VideoRateControlLayerCodec>,
}

impl VideoRateControlLayer {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.average_bitrate);
        writer.u64(self.max_bitrate);
        writer.u32(self.frame_rate_numerator);
        writer.u32(self.frame_rate_denominator);
        match self.codec {
            Some(codec) => {
                writer.bool(true);
                codec.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            average_bitrate: reader.u64()?,
            max_bitrate: reader.u64()?,
            frame_rate_numerator: reader.u32()?,
            frame_rate_denominator: reader.u32()?,
            codec: if reader.bool()? {
                Some(VideoRateControlLayerCodec::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncodeRateControl {
    pub flags: u32,
    pub rate_control_mode: u32,
    pub layers: Vec<VideoRateControlLayer>,
    pub virtual_buffer_size_in_ms: u32,
    pub initial_virtual_buffer_size_in_ms: u32,
}

impl VideoEncodeRateControl {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.rate_control_mode);
        put_vec(writer, &self.layers, |writer, layer| {
            layer.encode(writer);
            Ok(())
        })?;
        writer.u32(self.virtual_buffer_size_in_ms);
        writer.u32(self.initial_virtual_buffer_size_in_ms);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            rate_control_mode: reader.u32()?,
            layers: get_vec(reader, VideoRateControlLayer::decode)?,
            virtual_buffer_size_in_ms: reader.u32()?,
            initial_virtual_buffer_size_in_ms: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoRateControl {
    pub flags: u32,
    pub gop_frame_count: u32,
    pub period: u32,
    pub consecutive_b_frame_count: u32,
    pub temporal_layer_count: u32,
}

impl VideoRateControl {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.flags);
        writer.u32(self.gop_frame_count);
        writer.u32(self.period);
        writer.u32(self.consecutive_b_frame_count);
        writer.u32(self.temporal_layer_count);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            gop_frame_count: reader.u32()?,
            period: reader.u32()?,
            consecutive_b_frame_count: reader.u32()?,
            temporal_layer_count: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoGopRemaining {
    H264 {
        use_remaining: bool,
        i: u32,
        p: u32,
        b: u32,
    },
    H265 {
        use_remaining: bool,
        i: u32,
        p: u32,
        b: u32,
    },
    Av1 {
        use_remaining: bool,
        intra: u32,
        predictive: u32,
        bipredictive: u32,
    },
}

impl VideoGopRemaining {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::H264 {
                use_remaining,
                i,
                p,
                b,
            } => {
                writer.u8(0);
                writer.bool(use_remaining);
                writer.u32(i);
                writer.u32(p);
                writer.u32(b);
            }
            Self::H265 {
                use_remaining,
                i,
                p,
                b,
            } => {
                writer.u8(1);
                writer.bool(use_remaining);
                writer.u32(i);
                writer.u32(p);
                writer.u32(b);
            }
            Self::Av1 {
                use_remaining,
                intra,
                predictive,
                bipredictive,
            } => {
                writer.u8(2);
                writer.bool(use_remaining);
                writer.u32(intra);
                writer.u32(predictive);
                writer.u32(bipredictive);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264 {
                use_remaining: reader.bool()?,
                i: reader.u32()?,
                p: reader.u32()?,
                b: reader.u32()?,
            },
            1 => Self::H265 {
                use_remaining: reader.bool()?,
                i: reader.u32()?,
                p: reader.u32()?,
                b: reader.u32()?,
            },
            2 => Self::Av1 {
                use_remaining: reader.bool()?,
                intra: reader.u32()?,
                predictive: reader.u32()?,
                bipredictive: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video gop remaining",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VideoRateControlState {
    pub rate_control: Option<VideoEncodeRateControl>,
    pub h264: Option<VideoRateControl>,
    pub h265: Option<VideoRateControl>,
    pub av1: Option<VideoRateControl>,
}

impl VideoRateControlState {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match &self.rate_control {
            Some(rate_control) => {
                writer.bool(true);
                rate_control.encode(writer)?;
            }
            None => writer.bool(false),
        }
        for rate_control in [&self.h264, &self.h265, &self.av1] {
            match rate_control {
                Some(rate_control) => {
                    writer.bool(true);
                    rate_control.encode(writer);
                }
                None => writer.bool(false),
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            rate_control: if reader.bool()? {
                Some(VideoEncodeRateControl::decode(reader)?)
            } else {
                None
            },
            h264: if reader.bool()? {
                Some(VideoRateControl::decode(reader)?)
            } else {
                None
            },
            h265: if reader.bool()? {
                Some(VideoRateControl::decode(reader)?)
            } else {
                None
            },
            av1: if reader.bool()? {
                Some(VideoRateControl::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoBeginCoding {
    pub flags: u32,
    pub session: ObjectId,
    pub parameters: Option<ObjectId>,
    pub reference_slots: Vec<VideoReferenceSlot>,
    pub rate_control: VideoRateControlState,
    pub gop_remaining: Option<VideoGopRemaining>,
}

impl VideoBeginCoding {
    pub fn encode_body(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.session.raw());
        put_option_u32(writer, self.parameters.map(ObjectId::raw));
        put_vec(writer, &self.reference_slots, |writer, slot| {
            slot.encode(writer)
        })?;
        self.rate_control.encode(writer)?;
        match self.gop_remaining {
            Some(value) => {
                writer.bool(true);
                value.encode(writer);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode_body(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            session: crate::vulkan::command::read_object(reader)?,
            parameters: get_option_u32(reader)?.map(|raw| {
                let id = ObjectId::from_raw(raw);
                crate::vulkan::command::note_object(id);
                id
            }),
            reference_slots: get_vec(reader, VideoReferenceSlot::decode)?,
            rate_control: VideoRateControlState::decode(reader)?,
            gop_remaining: if reader.bool()? {
                Some(VideoGopRemaining::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VideoCodingControl {
    pub flags: u32,
    pub quality_level: Option<u32>,
    pub rate_control: VideoRateControlState,
}

impl VideoCodingControl {
    pub fn encode_body(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        put_option_u32(writer, self.quality_level);
        self.rate_control.encode(writer)
    }

    pub fn decode_body(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            quality_level: get_option_u32(reader)?,
            rate_control: VideoRateControlState::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeH264Picture {
    pub std_picture: StdBlob,
    pub slice_offsets: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeH265Picture {
    pub std_picture: StdBlob,
    pub slice_segment_offsets: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeAv1Picture {
    pub std_picture: StdBlob,
    pub reference_name_slot_indices: [i32; MAX_VIDEO_AV1_REFERENCES],
    pub frame_header_offset: u32,
    pub tile_offsets: Vec<u32>,
    pub tile_sizes: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeVp9Picture {
    pub std_picture: StdBlob,
    pub reference_name_slot_indices: [i32; MAX_VIDEO_VP9_REFERENCES],
    pub uncompressed_header_offset: u32,
    pub compressed_header_offset: u32,
    pub tiles_offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoDecodePicture {
    H264(VideoDecodeH264Picture),
    H265(VideoDecodeH265Picture),
    Av1(VideoDecodeAv1Picture),
    Vp9(VideoDecodeVp9Picture),
}

impl VideoDecodePicture {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::H264(picture) => {
                writer.u8(0);
                put_std(writer, &picture.std_picture)?;
                put_vec(writer, &picture.slice_offsets, |writer, value| {
                    writer.u32(*value);
                    Ok(())
                })?;
            }
            Self::H265(picture) => {
                writer.u8(1);
                put_std(writer, &picture.std_picture)?;
                put_vec(writer, &picture.slice_segment_offsets, |writer, value| {
                    writer.u32(*value);
                    Ok(())
                })?;
            }
            Self::Av1(picture) => {
                writer.u8(2);
                put_std(writer, &picture.std_picture)?;
                for index in picture.reference_name_slot_indices {
                    writer.i32(index);
                }
                writer.u32(picture.frame_header_offset);
                put_vec(writer, &picture.tile_offsets, |writer, value| {
                    writer.u32(*value);
                    Ok(())
                })?;
                put_vec(writer, &picture.tile_sizes, |writer, value| {
                    writer.u32(*value);
                    Ok(())
                })?;
            }
            Self::Vp9(picture) => {
                writer.u8(3);
                put_std(writer, &picture.std_picture)?;
                for index in picture.reference_name_slot_indices {
                    writer.i32(index);
                }
                writer.u32(picture.uncompressed_header_offset);
                writer.u32(picture.compressed_header_offset);
                writer.u32(picture.tiles_offset);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264(VideoDecodeH264Picture {
                std_picture: get_std(reader)?,
                slice_offsets: get_vec(reader, |reader| Ok(reader.u32()?))?,
            }),
            1 => Self::H265(VideoDecodeH265Picture {
                std_picture: get_std(reader)?,
                slice_segment_offsets: get_vec(reader, |reader| Ok(reader.u32()?))?,
            }),
            2 => {
                let std_picture = get_std(reader)?;
                let mut reference_name_slot_indices = [0; MAX_VIDEO_AV1_REFERENCES];
                for index in &mut reference_name_slot_indices {
                    *index = reader.i32()?;
                }
                Self::Av1(VideoDecodeAv1Picture {
                    std_picture,
                    reference_name_slot_indices,
                    frame_header_offset: reader.u32()?,
                    tile_offsets: get_vec(reader, |reader| Ok(reader.u32()?))?,
                    tile_sizes: get_vec(reader, |reader| Ok(reader.u32()?))?,
                })
            }
            3 => {
                let std_picture = get_std(reader)?;
                let mut reference_name_slot_indices = [0; MAX_VIDEO_VP9_REFERENCES];
                for index in &mut reference_name_slot_indices {
                    *index = reader.i32()?;
                }
                Self::Vp9(VideoDecodeVp9Picture {
                    std_picture,
                    reference_name_slot_indices,
                    uncompressed_header_offset: reader.u32()?,
                    compressed_header_offset: reader.u32()?,
                    tiles_offset: reader.u32()?,
                })
            }
            value => {
                return Err(Error::UnknownTag {
                    kind: "video decode picture",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoInlineSessionParameters {
    H264 {
        sps: Option<StdBlob>,
        pps: Option<StdBlob>,
    },
    H265 {
        vps: Option<StdBlob>,
        sps: Option<StdBlob>,
        pps: Option<StdBlob>,
    },
    Av1 {
        sequence_header: Option<StdBlob>,
    },
}

impl VideoInlineSessionParameters {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::H264 { sps, pps } => {
                writer.u8(0);
                put_option_std(writer, sps.as_ref())?;
                put_option_std(writer, pps.as_ref())?;
            }
            Self::H265 { vps, sps, pps } => {
                writer.u8(1);
                put_option_std(writer, vps.as_ref())?;
                put_option_std(writer, sps.as_ref())?;
                put_option_std(writer, pps.as_ref())?;
            }
            Self::Av1 { sequence_header } => {
                writer.u8(2);
                put_option_std(writer, sequence_header.as_ref())?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264 {
                sps: get_option_std(reader)?,
                pps: get_option_std(reader)?,
            },
            1 => Self::H265 {
                vps: get_option_std(reader)?,
                sps: get_option_std(reader)?,
                pps: get_option_std(reader)?,
            },
            2 => Self::Av1 {
                sequence_header: get_option_std(reader)?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "video inline session parameters",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecode {
    pub flags: u32,
    pub src_buffer: ObjectId,
    pub src_buffer_offset: u64,
    pub src_buffer_range: u64,
    pub dst_picture: VideoPictureResource,
    pub setup_reference_slot: Option<VideoReferenceSlot>,
    pub reference_slots: Vec<VideoReferenceSlot>,
    pub picture: VideoDecodePicture,
    pub inline_query: Option<VideoInlineQuery>,
    pub inline_parameters: Option<VideoInlineSessionParameters>,
}

impl VideoDecode {
    pub fn deep_bytes(&self) -> u64 {
        let picture = match &self.picture {
            VideoDecodePicture::H264(picture) => picture
                .std_picture
                .deep_bytes()
                .saturating_add(heap_vec(&picture.slice_offsets)),
            VideoDecodePicture::H265(picture) => picture
                .std_picture
                .deep_bytes()
                .saturating_add(heap_vec(&picture.slice_segment_offsets)),
            VideoDecodePicture::Av1(picture) => picture
                .std_picture
                .deep_bytes()
                .saturating_add(heap_vec(&picture.tile_offsets))
                .saturating_add(heap_vec(&picture.tile_sizes)),
            VideoDecodePicture::Vp9(picture) => picture.std_picture.deep_bytes(),
        };
        let slots = self
            .reference_slots
            .iter()
            .chain(self.setup_reference_slot.iter())
            .fold(heap_vec(&self.reference_slots), |total, slot| {
                total.saturating_add(slot.codec.as_ref().map_or(0, codec_deep_bytes))
            });
        (std::mem::size_of::<Self>() as u64)
            .saturating_add(picture)
            .saturating_add(slots)
    }

    pub fn encode_body(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.src_buffer.raw());
        writer.u64(self.src_buffer_offset);
        writer.u64(self.src_buffer_range);
        self.dst_picture.encode(writer);
        match &self.setup_reference_slot {
            Some(slot) => {
                writer.bool(true);
                slot.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.reference_slots, |writer, slot| {
            slot.encode(writer)
        })?;
        self.picture.encode(writer)?;
        match &self.inline_query {
            Some(query) => {
                writer.bool(true);
                query.encode(writer);
            }
            None => writer.bool(false),
        }
        match &self.inline_parameters {
            Some(parameters) => {
                writer.bool(true);
                parameters.encode(writer)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode_body(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            src_buffer: crate::vulkan::command::read_object(reader)?,
            src_buffer_offset: reader.u64()?,
            src_buffer_range: reader.u64()?,
            dst_picture: VideoPictureResource::decode(reader)?,
            setup_reference_slot: if reader.bool()? {
                Some(VideoReferenceSlot::decode(reader)?)
            } else {
                None
            },
            reference_slots: get_vec(reader, VideoReferenceSlot::decode)?,
            picture: VideoDecodePicture::decode(reader)?,
            inline_query: if reader.bool()? {
                Some(VideoInlineQuery::decode(reader)?)
            } else {
                None
            },
            inline_parameters: if reader.bool()? {
                Some(VideoInlineSessionParameters::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncodeH264Slice {
    pub constant_qp: i32,
    pub slice_header: StdBlob,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncodeH264Picture {
    pub std_picture: StdBlob,
    pub generate_prefix_nalu: bool,
    pub slices: Vec<VideoEncodeH264Slice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncodeH265Slice {
    pub constant_qp: i32,
    pub slice_header: StdBlob,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncodeH265Picture {
    pub std_picture: StdBlob,
    pub slices: Vec<VideoEncodeH265Slice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncodeAv1Picture {
    pub prediction_mode: u32,
    pub rate_control_group: u32,
    pub constant_q_index: u32,
    pub std_picture: StdBlob,
    pub reference_name_slot_indices: [i32; MAX_VIDEO_AV1_REFERENCES],
    pub primary_reference_cdf_only: bool,
    pub generate_obu_extension_header: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoEncodePicture {
    H264(VideoEncodeH264Picture),
    H265(VideoEncodeH265Picture),
    Av1(VideoEncodeAv1Picture),
}

impl VideoEncodePicture {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::H264(picture) => {
                writer.u8(0);
                put_std(writer, &picture.std_picture)?;
                writer.bool(picture.generate_prefix_nalu);
                put_vec(writer, &picture.slices, |writer, slice| {
                    writer.i32(slice.constant_qp);
                    put_std(writer, &slice.slice_header)
                })?;
            }
            Self::H265(picture) => {
                writer.u8(1);
                put_std(writer, &picture.std_picture)?;
                put_vec(writer, &picture.slices, |writer, slice| {
                    writer.i32(slice.constant_qp);
                    put_std(writer, &slice.slice_header)
                })?;
            }
            Self::Av1(picture) => {
                writer.u8(2);
                writer.u32(picture.prediction_mode);
                writer.u32(picture.rate_control_group);
                writer.u32(picture.constant_q_index);
                put_std(writer, &picture.std_picture)?;
                for index in picture.reference_name_slot_indices {
                    writer.i32(index);
                }
                writer.bool(picture.primary_reference_cdf_only);
                writer.bool(picture.generate_obu_extension_header);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::H264(VideoEncodeH264Picture {
                std_picture: get_std(reader)?,
                generate_prefix_nalu: reader.bool()?,
                slices: get_vec(reader, |reader| {
                    Ok(VideoEncodeH264Slice {
                        constant_qp: reader.i32()?,
                        slice_header: get_std(reader)?,
                    })
                })?,
            }),
            1 => Self::H265(VideoEncodeH265Picture {
                std_picture: get_std(reader)?,
                slices: get_vec(reader, |reader| {
                    Ok(VideoEncodeH265Slice {
                        constant_qp: reader.i32()?,
                        slice_header: get_std(reader)?,
                    })
                })?,
            }),
            2 => {
                let prediction_mode = reader.u32()?;
                let rate_control_group = reader.u32()?;
                let constant_q_index = reader.u32()?;
                let std_picture = get_std(reader)?;
                let mut reference_name_slot_indices = [0; MAX_VIDEO_AV1_REFERENCES];
                for index in &mut reference_name_slot_indices {
                    *index = reader.i32()?;
                }
                Self::Av1(VideoEncodeAv1Picture {
                    prediction_mode,
                    rate_control_group,
                    constant_q_index,
                    std_picture,
                    reference_name_slot_indices,
                    primary_reference_cdf_only: reader.bool()?,
                    generate_obu_extension_header: reader.bool()?,
                })
            }
            value => {
                return Err(Error::UnknownTag {
                    kind: "video encode picture",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoQuantizationMap {
    pub view: ObjectId,
    pub extent: [u32; 2],
}

impl VideoQuantizationMap {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.view.raw());
        writer.u32(self.extent[0]);
        writer.u32(self.extent[1]);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            view: crate::vulkan::command::read_object(reader)?,
            extent: [reader.u32()?, reader.u32()?],
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDownsampledPictures {
    pub downsample_factors: u32,
    pub pictures: Vec<VideoPictureResource>,
    pub filter_class: u32,
    pub reference_source: u32,
    pub components: u32,
}

impl VideoDownsampledPictures {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.downsample_factors);
        put_vec(writer, &self.pictures, |writer, picture| {
            picture.encode(writer);
            Ok(())
        })?;
        writer.u32(self.filter_class);
        writer.u32(self.reference_source);
        writer.u32(self.components);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            downsample_factors: reader.u32()?,
            pictures: get_vec(reader, VideoPictureResource::decode)?,
            filter_class: reader.u32()?,
            reference_source: reader.u32()?,
            components: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncode {
    pub flags: u32,
    pub dst_buffer: ObjectId,
    pub dst_buffer_offset: u64,
    pub dst_buffer_range: u64,
    pub src_picture: VideoPictureResource,
    pub setup_reference_slot: Option<VideoReferenceSlot>,
    pub reference_slots: Vec<VideoReferenceSlot>,
    pub picture: VideoEncodePicture,
    pub inline_query: Option<VideoInlineQuery>,
    pub intra_refresh: Option<[u32; 2]>,
    pub quantization_map: Option<VideoQuantizationMap>,
    pub rate_limited_quantization_map: Option<bool>,
    pub downsampled: Option<VideoDownsampledPictures>,
    pub preceding_externally_encoded_bytes: u32,
}

impl VideoEncode {
    pub fn deep_bytes(&self) -> u64 {
        let picture = match &self.picture {
            VideoEncodePicture::H264(picture) => picture.std_picture.deep_bytes().saturating_add(
                picture
                    .slices
                    .iter()
                    .fold(heap_vec(&picture.slices), |total, slice| {
                        total.saturating_add(slice.slice_header.deep_bytes())
                    }),
            ),
            VideoEncodePicture::H265(picture) => picture.std_picture.deep_bytes().saturating_add(
                picture
                    .slices
                    .iter()
                    .fold(heap_vec(&picture.slices), |total, slice| {
                        total.saturating_add(slice.slice_header.deep_bytes())
                    }),
            ),
            VideoEncodePicture::Av1(picture) => picture.std_picture.deep_bytes(),
        };
        let slots = self
            .reference_slots
            .iter()
            .chain(self.setup_reference_slot.iter())
            .fold(heap_vec(&self.reference_slots), |total, slot| {
                total.saturating_add(slot.codec.as_ref().map_or(0, codec_deep_bytes))
            });
        let downsampled = self
            .downsampled
            .as_ref()
            .map_or(0, |downsampled| heap_vec(&downsampled.pictures));
        (std::mem::size_of::<Self>() as u64)
            .saturating_add(picture)
            .saturating_add(slots)
            .saturating_add(downsampled)
    }

    pub fn encode_body(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.dst_buffer.raw());
        writer.u64(self.dst_buffer_offset);
        writer.u64(self.dst_buffer_range);
        self.src_picture.encode(writer);
        match &self.setup_reference_slot {
            Some(slot) => {
                writer.bool(true);
                slot.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.reference_slots, |writer, slot| {
            slot.encode(writer)
        })?;
        self.picture.encode(writer)?;
        match &self.inline_query {
            Some(query) => {
                writer.bool(true);
                query.encode(writer);
            }
            None => writer.bool(false),
        }
        match self.intra_refresh {
            Some(values) => {
                writer.bool(true);
                writer.u32(values[0]);
                writer.u32(values[1]);
            }
            None => writer.bool(false),
        }
        match &self.quantization_map {
            Some(map) => {
                writer.bool(true);
                map.encode(writer);
            }
            None => writer.bool(false),
        }
        match self.rate_limited_quantization_map {
            Some(value) => {
                writer.bool(true);
                writer.bool(value);
            }
            None => writer.bool(false),
        }
        match &self.downsampled {
            Some(downsampled) => {
                writer.bool(true);
                downsampled.encode(writer)?;
            }
            None => writer.bool(false),
        }
        writer.u32(self.preceding_externally_encoded_bytes);
        Ok(())
    }

    pub fn decode_body(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            dst_buffer: crate::vulkan::command::read_object(reader)?,
            dst_buffer_offset: reader.u64()?,
            dst_buffer_range: reader.u64()?,
            src_picture: VideoPictureResource::decode(reader)?,
            setup_reference_slot: if reader.bool()? {
                Some(VideoReferenceSlot::decode(reader)?)
            } else {
                None
            },
            reference_slots: get_vec(reader, VideoReferenceSlot::decode)?,
            picture: VideoEncodePicture::decode(reader)?,
            inline_query: if reader.bool()? {
                Some(VideoInlineQuery::decode(reader)?)
            } else {
                None
            },
            intra_refresh: if reader.bool()? {
                Some([reader.u32()?, reader.u32()?])
            } else {
                None
            },
            quantization_map: if reader.bool()? {
                Some(VideoQuantizationMap::decode(reader)?)
            } else {
                None
            },
            rate_limited_quantization_map: if reader.bool()? {
                Some(reader.bool()?)
            } else {
                None
            },
            downsampled: if reader.bool()? {
                Some(VideoDownsampledPictures::decode(reader)?)
            } else {
                None
            },
            preceding_externally_encoded_bytes: reader.u32()?,
        })
    }
}

fn heap_vec<T>(items: &Vec<T>) -> u64 {
    (items.capacity() as u64).saturating_mul(std::mem::size_of::<T>() as u64)
}

fn codec_deep_bytes(codec: &VideoDpbSlot) -> u64 {
    match codec {
        VideoDpbSlot::DecodeH264(blob)
        | VideoDpbSlot::DecodeH265(blob)
        | VideoDpbSlot::DecodeAv1(blob)
        | VideoDpbSlot::EncodeH264(blob)
        | VideoDpbSlot::EncodeH265(blob)
        | VideoDpbSlot::EncodeAv1(blob) => blob.deep_bytes(),
    }
}

impl VideoBeginCoding {
    pub fn deep_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>() as u64)
            .saturating_add(heap_vec(&self.reference_slots))
            .saturating_add(self.rate_control.deep_bytes())
    }
}

impl VideoCodingControl {
    pub fn deep_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>() as u64).saturating_add(self.rate_control.deep_bytes())
    }
}

impl VideoRateControlState {
    fn deep_bytes(&self) -> u64 {
        self.rate_control
            .as_ref()
            .map_or(0, |rate_control| heap_vec(&rate_control.layers))
    }
}

pub fn put_std_blob(writer: &mut Writer, value: &StdBlob) -> Result<()> {
    value.encode(writer, 0)
}

pub fn get_std_blob(reader: &mut Reader<'_>) -> Result<StdBlob> {
    StdBlob::decode(reader, 0)
}

pub fn put_optional_std_blob(writer: &mut Writer, value: Option<&StdBlob>) -> Result<()> {
    put_option_std(writer, value)
}

pub fn get_optional_std_blob(reader: &mut Reader<'_>) -> Result<Option<StdBlob>> {
    get_option_std(reader)
}

pub fn put_optional_std_array(writer: &mut Writer, value: Option<&StdBlob>) -> Result<()> {
    put_blob_array(writer, value)
}

pub fn get_optional_std_array(reader: &mut Reader<'_>) -> Result<Option<StdBlob>> {
    get_blob_array(reader)
}
