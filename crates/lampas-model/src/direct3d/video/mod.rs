use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use super::{Rect, get_option_object, put_option_object};
use crate::error::{Error, Result};

pub mod encode;
pub mod extension;
pub use encode::*;
pub use extension::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoRational {
    pub numerator: u32,
    pub denominator: u32,
}

impl VideoRational {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.numerator);
        writer.u32(self.denominator);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            numerator: reader.u32()?,
            denominator: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoSizeRange {
    pub max_width: u32,
    pub max_height: u32,
    pub min_width: u32,
    pub min_height: u32,
}

impl VideoSizeRange {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.max_width);
        writer.u32(self.max_height);
        writer.u32(self.min_width);
        writer.u32(self.min_height);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            max_width: reader.u32()?,
            max_height: reader.u32()?,
            min_width: reader.u32()?,
            min_height: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoDecodeConfiguration {
    pub decode_profile: [u8; 16],
    pub bitstream_encryption: i32,
    pub interlace_type: i32,
}

impl VideoDecodeConfiguration {
    fn encode(self, writer: &mut Writer) {
        writer.bytes(&self.decode_profile);
        writer.i32(self.bitstream_encryption);
        writer.i32(self.interlace_type);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            decode_profile: get_guid(reader)?,
            bitstream_encryption: reader.i32()?,
            interlace_type: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoDecoderDesc {
    pub node_mask: u32,
    pub configuration: VideoDecodeConfiguration,
}

impl VideoDecoderDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.node_mask);
        self.configuration.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_mask: reader.u32()?,
            configuration: VideoDecodeConfiguration::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoDecoderHeapDesc {
    pub node_mask: u32,
    pub configuration: VideoDecodeConfiguration,
    pub decode_width: u32,
    pub decode_height: u32,
    pub format: u32,
    pub frame_rate: VideoRational,
    pub bit_rate: u32,
    pub max_decode_picture_buffer_count: u32,
}

impl VideoDecoderHeapDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.node_mask);
        self.configuration.encode(writer);
        writer.u32(self.decode_width);
        writer.u32(self.decode_height);
        writer.u32(self.format);
        self.frame_rate.encode(writer);
        writer.u32(self.bit_rate);
        writer.u32(self.max_decode_picture_buffer_count);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_mask: reader.u32()?,
            configuration: VideoDecodeConfiguration::decode(reader)?,
            decode_width: reader.u32()?,
            decode_height: reader.u32()?,
            format: reader.u32()?,
            frame_rate: VideoRational::decode(reader)?,
            bit_rate: reader.u32()?,
            max_decode_picture_buffer_count: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoMotionEstimatorDesc {
    pub node_mask: u32,
    pub input_format: u32,
    pub block_size: i32,
    pub precision: i32,
    pub size_range: VideoSizeRange,
}

impl VideoMotionEstimatorDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.node_mask);
        writer.u32(self.input_format);
        writer.i32(self.block_size);
        writer.i32(self.precision);
        self.size_range.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_mask: reader.u32()?,
            input_format: reader.u32()?,
            block_size: reader.i32()?,
            precision: reader.i32()?,
            size_range: VideoSizeRange::decode(reader)?,
        })
    }
}

pub type VideoMotionVectorHeapDesc = VideoMotionEstimatorDesc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoLutTransformConfiguration {
    pub config_flags: u32,
    pub upsampled_chroma_input: i32,
    pub format_1dlut: u32,
    pub format_3dlut: u32,
    pub color_space_3dlut_output: i32,
    pub interpolation_3dlut: i32,
    pub dimension_3dlut: i32,
}

impl VideoLutTransformConfiguration {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.config_flags);
        writer.i32(self.upsampled_chroma_input);
        writer.u32(self.format_1dlut);
        writer.u32(self.format_3dlut);
        writer.i32(self.color_space_3dlut_output);
        writer.i32(self.interpolation_3dlut);
        writer.i32(self.dimension_3dlut);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            config_flags: reader.u32()?,
            upsampled_chroma_input: reader.i32()?,
            format_1dlut: reader.u32()?,
            format_3dlut: reader.u32()?,
            color_space_3dlut_output: reader.i32()?,
            interpolation_3dlut: reader.i32()?,
            dimension_3dlut: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoLumaKey {
    pub enable: bool,
    pub lower: f32,
    pub upper: f32,
}

impl VideoLumaKey {
    fn encode(self, writer: &mut Writer) {
        writer.bool(self.enable);
        writer.f32(self.lower);
        writer.f32(self.upper);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            enable: reader.bool()?,
            lower: reader.f32()?,
            upper: reader.f32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoProcessInputStreamDesc {
    pub format: u32,
    pub color_space: i32,
    pub source_aspect_ratio: VideoRational,
    pub destination_aspect_ratio: VideoRational,
    pub frame_rate: VideoRational,
    pub source_size_range: VideoSizeRange,
    pub destination_size_range: VideoSizeRange,
    pub enable_orientation: bool,
    pub filter_flags: u32,
    pub stereo_format: i32,
    pub field_type: i32,
    pub deinterlace_mode: u32,
    pub enable_alpha_blending: bool,
    pub luma_key: VideoLumaKey,
    pub num_past_frames: u32,
    pub num_future_frames: u32,
    pub enable_auto_processing: bool,
    pub configuration_lut: VideoLutTransformConfiguration,
}

impl VideoProcessInputStreamDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.format);
        writer.i32(self.color_space);
        self.source_aspect_ratio.encode(writer);
        self.destination_aspect_ratio.encode(writer);
        self.frame_rate.encode(writer);
        self.source_size_range.encode(writer);
        self.destination_size_range.encode(writer);
        writer.bool(self.enable_orientation);
        writer.u32(self.filter_flags);
        writer.i32(self.stereo_format);
        writer.i32(self.field_type);
        writer.u32(self.deinterlace_mode);
        writer.bool(self.enable_alpha_blending);
        self.luma_key.encode(writer);
        writer.u32(self.num_past_frames);
        writer.u32(self.num_future_frames);
        writer.bool(self.enable_auto_processing);
        self.configuration_lut.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            color_space: reader.i32()?,
            source_aspect_ratio: VideoRational::decode(reader)?,
            destination_aspect_ratio: VideoRational::decode(reader)?,
            frame_rate: VideoRational::decode(reader)?,
            source_size_range: VideoSizeRange::decode(reader)?,
            destination_size_range: VideoSizeRange::decode(reader)?,
            enable_orientation: reader.bool()?,
            filter_flags: reader.u32()?,
            stereo_format: reader.i32()?,
            field_type: reader.i32()?,
            deinterlace_mode: reader.u32()?,
            enable_alpha_blending: reader.bool()?,
            luma_key: VideoLumaKey::decode(reader)?,
            num_past_frames: reader.u32()?,
            num_future_frames: reader.u32()?,
            enable_auto_processing: reader.bool()?,
            configuration_lut: VideoLutTransformConfiguration::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoProcessOutputStreamDesc {
    pub format: u32,
    pub color_space: i32,
    pub alpha_fill_mode: i32,
    pub alpha_fill_mode_source_stream_index: u32,
    pub background_color: [f32; 4],
    pub frame_rate: VideoRational,
    pub enable_stereo: bool,
}

impl VideoProcessOutputStreamDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.format);
        writer.i32(self.color_space);
        writer.i32(self.alpha_fill_mode);
        writer.u32(self.alpha_fill_mode_source_stream_index);
        for component in self.background_color {
            writer.f32(component);
        }
        self.frame_rate.encode(writer);
        writer.bool(self.enable_stereo);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            color_space: reader.i32()?,
            alpha_fill_mode: reader.i32()?,
            alpha_fill_mode_source_stream_index: reader.u32()?,
            background_color: [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?],
            frame_rate: VideoRational::decode(reader)?,
            enable_stereo: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VideoObject {
    Decoder {
        desc: VideoDecoderDesc,
        protected_session: Option<ObjectId>,
    },
    DecoderHeap {
        desc: VideoDecoderHeapDesc,
        protected_session: Option<ObjectId>,
    },
    Processor {
        node_mask: u32,
        protected_session: Option<ObjectId>,
        output: VideoProcessOutputStreamDesc,
        inputs: Vec<VideoProcessInputStreamDesc>,
        lut: bool,
    },
    MotionEstimator {
        desc: VideoMotionEstimatorDesc,
        protected_session: Option<ObjectId>,
    },
    MotionVectorHeap {
        desc: VideoMotionVectorHeapDesc,
        protected_session: Option<ObjectId>,
    },
    Encoder {
        desc: VideoEncoderDesc,
        protected_session: Option<ObjectId>,
    },
    EncoderHeap {
        desc: VideoEncoderHeapDesc,
        protected_session: Option<ObjectId>,
    },
    ExtensionCommand {
        desc: VideoExtensionCommandDesc,
        parameters: VideoParameterPayload,
        protected_session: Option<ObjectId>,
    },
}

impl VideoObject {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Decoder { .. } => "video decoder",
            Self::DecoderHeap { .. } => "video decoder heap",
            Self::Processor { .. } => "video processor",
            Self::MotionEstimator { .. } => "video motion estimator",
            Self::MotionVectorHeap { .. } => "video motion vector heap",
            Self::Encoder { .. } => "video encoder",
            Self::EncoderHeap { .. } => "video encoder heap",
            Self::ExtensionCommand { .. } => "video extension command",
        }
    }

    pub fn protected_session(&self) -> Option<ObjectId> {
        match self {
            Self::Decoder {
                protected_session, ..
            }
            | Self::DecoderHeap {
                protected_session, ..
            }
            | Self::Processor {
                protected_session, ..
            }
            | Self::MotionEstimator {
                protected_session, ..
            }
            | Self::MotionVectorHeap {
                protected_session, ..
            }
            | Self::Encoder {
                protected_session, ..
            }
            | Self::EncoderHeap {
                protected_session, ..
            }
            | Self::ExtensionCommand {
                protected_session, ..
            } => *protected_session,
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Decoder {
                desc,
                protected_session,
            } => {
                writer.u8(0);
                desc.encode(writer);
                put_option_object(writer, *protected_session);
            }
            Self::DecoderHeap {
                desc,
                protected_session,
            } => {
                writer.u8(1);
                desc.encode(writer);
                put_option_object(writer, *protected_session);
            }
            Self::Processor {
                node_mask,
                protected_session,
                output,
                inputs,
                lut,
            } => {
                writer.u8(2);
                writer.u32(*node_mask);
                put_option_object(writer, *protected_session);
                output.encode(writer);
                writer.count(inputs.len())?;
                for input in inputs {
                    input.encode(writer);
                }
                writer.bool(*lut);
            }
            Self::MotionEstimator {
                desc,
                protected_session,
            } => {
                writer.u8(3);
                desc.encode(writer);
                put_option_object(writer, *protected_session);
            }
            Self::MotionVectorHeap {
                desc,
                protected_session,
            } => {
                writer.u8(4);
                desc.encode(writer);
                put_option_object(writer, *protected_session);
            }
            Self::Encoder {
                desc,
                protected_session,
            } => {
                writer.u8(5);
                desc.encode(writer);
                put_option_object(writer, *protected_session);
            }
            Self::EncoderHeap {
                desc,
                protected_session,
            } => {
                writer.u8(6);
                desc.encode(writer)?;
                put_option_object(writer, *protected_session);
            }
            Self::ExtensionCommand {
                desc,
                parameters,
                protected_session,
            } => {
                writer.u8(7);
                desc.encode(writer);
                parameters.encode(writer)?;
                put_option_object(writer, *protected_session);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Decoder {
                desc: VideoDecoderDesc::decode(reader)?,
                protected_session: get_option_object(reader)?,
            },
            1 => Self::DecoderHeap {
                desc: VideoDecoderHeapDesc::decode(reader)?,
                protected_session: get_option_object(reader)?,
            },
            2 => {
                let node_mask = reader.u32()?;
                let protected_session = get_option_object(reader)?;
                let output = VideoProcessOutputStreamDesc::decode(reader)?;
                let count = reader.count()?;
                let mut inputs = Vec::with_capacity(count.min(60));
                for _ in 0..count {
                    inputs.push(VideoProcessInputStreamDesc::decode(reader)?);
                }
                let lut = reader.bool()?;
                Self::Processor {
                    node_mask,
                    protected_session,
                    output,
                    inputs,
                    lut,
                }
            }
            3 => Self::MotionEstimator {
                desc: VideoMotionEstimatorDesc::decode(reader)?,
                protected_session: get_option_object(reader)?,
            },
            4 => Self::MotionVectorHeap {
                desc: VideoMotionVectorHeapDesc::decode(reader)?,
                protected_session: get_option_object(reader)?,
            },
            5 => Self::Encoder {
                desc: VideoEncoderDesc::decode(reader)?,
                protected_session: get_option_object(reader)?,
            },
            6 => Self::EncoderHeap {
                desc: VideoEncoderHeapDesc::decode(reader)?,
                protected_session: get_option_object(reader)?,
            },
            7 => Self::ExtensionCommand {
                desc: VideoExtensionCommandDesc::decode(reader)?,
                parameters: VideoParameterPayload::decode(reader)?,
                protected_session: get_option_object(reader)?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "direct3d video object",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeFrameArgument {
    pub argument_type: i32,
    pub data: Vec<u8>,
}

impl VideoDecodeFrameArgument {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.i32(self.argument_type);
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            argument_type: reader.i32()?,
            data: reader.bytes()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoDecodeReferenceFrame {
    pub texture: Option<ObjectId>,
    pub subresource: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeCompressedBitstream {
    pub buffer: Option<ObjectId>,
    pub offset: u64,
    pub size: u64,
}

impl VideoDecodeCompressedBitstream {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.buffer);
        writer.u64(self.offset);
        writer.u64(self.size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: get_option_object(reader)?,
            offset: reader.u64()?,
            size: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeInputArguments {
    pub frame_arguments: Vec<VideoDecodeFrameArgument>,
    pub reference_frames: Vec<VideoDecodeReferenceFrame>,
    pub reference_heaps: Option<Vec<Option<ObjectId>>>,
    pub compressed_bitstream: VideoDecodeCompressedBitstream,
    pub heap: Option<ObjectId>,
}

impl VideoDecodeInputArguments {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.frame_arguments.len())?;
        for argument in &self.frame_arguments {
            argument.encode(writer)?;
        }
        writer.count(self.reference_frames.len())?;
        for frame in &self.reference_frames {
            put_option_object(writer, frame.texture);
            writer.u32(frame.subresource);
        }
        match &self.reference_heaps {
            Some(heaps) => {
                writer.bool(true);
                writer.count(heaps.len())?;
                for heap in heaps {
                    put_option_object(writer, *heap);
                }
            }
            None => writer.bool(false),
        }
        self.compressed_bitstream.encode(writer);
        put_option_object(writer, self.heap);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let arguments = reader.count()?;
        if arguments > 10 {
            return Err(Error::OutOfRange {
                kind: "direct3d video decode frame argument",
                value: arguments as u64,
                limit: 10,
            });
        }
        let mut frame_arguments = Vec::with_capacity(arguments);
        for _ in 0..arguments {
            frame_arguments.push(VideoDecodeFrameArgument::decode(reader)?);
        }
        let count = reader.count()?;
        let mut reference_frames = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            reference_frames.push(VideoDecodeReferenceFrame {
                texture: get_option_object(reader)?,
                subresource: reader.u32()?,
            });
        }
        let reference_heaps = if reader.bool()? {
            let count = reader.count()?;
            let mut heaps = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                heaps.push(get_option_object(reader)?);
            }
            Some(heaps)
        } else {
            None
        };
        Ok(Self {
            frame_arguments,
            reference_frames,
            reference_heaps,
            compressed_bitstream: VideoDecodeCompressedBitstream::decode(reader)?,
            heap: get_option_object(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoDecodeConversion {
    pub enable: bool,
    pub reference_texture: Option<ObjectId>,
    pub reference_subresource: u32,
    pub output_color_space: i32,
    pub decode_color_space: i32,
    pub output_width: u32,
    pub output_height: u32,
}

impl VideoDecodeConversion {
    fn encode(&self, writer: &mut Writer) {
        writer.bool(self.enable);
        put_option_object(writer, self.reference_texture);
        writer.u32(self.reference_subresource);
        writer.i32(self.output_color_space);
        writer.i32(self.decode_color_space);
        writer.u32(self.output_width);
        writer.u32(self.output_height);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            enable: reader.bool()?,
            reference_texture: get_option_object(reader)?,
            reference_subresource: reader.u32()?,
            output_color_space: reader.i32()?,
            decode_color_space: reader.i32()?,
            output_width: reader.u32()?,
            output_height: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoDecodeHistogram {
    pub offset: u64,
    pub buffer: Option<ObjectId>,
}

impl VideoDecodeHistogram {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.offset);
        put_option_object(writer, self.buffer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            offset: reader.u64()?,
            buffer: get_option_object(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecodeOutputArguments {
    pub texture: Option<ObjectId>,
    pub subresource: u32,
    pub conversion: VideoDecodeConversion,
    pub histograms: Option<Vec<VideoDecodeHistogram>>,
}

impl VideoDecodeOutputArguments {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_object(writer, self.texture);
        writer.u32(self.subresource);
        self.conversion.encode(writer);
        match &self.histograms {
            Some(histograms) => {
                writer.bool(true);
                writer.count(histograms.len())?;
                for histogram in histograms {
                    histogram.encode(writer);
                }
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let texture = get_option_object(reader)?;
        let subresource = reader.u32()?;
        let conversion = VideoDecodeConversion::decode(reader)?;
        let histograms = if reader.bool()? {
            let count = reader.count()?;
            if count > 4 {
                return Err(Error::OutOfRange {
                    kind: "direct3d video decode output histogram",
                    value: count as u64,
                    limit: 4,
                });
            }
            let mut histograms = Vec::with_capacity(count);
            for _ in 0..count {
                histograms.push(VideoDecodeHistogram::decode(reader)?);
            }
            Some(histograms)
        } else {
            None
        };
        Ok(Self {
            texture,
            subresource,
            conversion,
            histograms,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoProcessSubresource {
    pub texture: Option<ObjectId>,
    pub subresource: u32,
}

impl VideoProcessSubresource {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoProcessInputStream {
    pub texture: Option<ObjectId>,
    pub subresource: u32,
    pub past_frames: Vec<VideoProcessSubresource>,
    pub future_frames: Vec<VideoProcessSubresource>,
}

impl VideoProcessInputStream {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_object(writer, self.texture);
        writer.u32(self.subresource);
        writer.count(self.past_frames.len())?;
        for frame in &self.past_frames {
            frame.encode(writer);
        }
        writer.count(self.future_frames.len())?;
        for frame in &self.future_frames {
            frame.encode(writer);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let texture = get_option_object(reader)?;
        let subresource = reader.u32()?;
        let past_count = reader.count()?;
        let mut past_frames = Vec::with_capacity(past_count.min(1 << 16));
        for _ in 0..past_count {
            past_frames.push(VideoProcessSubresource::decode(reader)?);
        }
        let future_count = reader.count()?;
        let mut future_frames = Vec::with_capacity(future_count.min(1 << 16));
        for _ in 0..future_count {
            future_frames.push(VideoProcessSubresource::decode(reader)?);
        }
        Ok(Self {
            texture,
            subresource,
            past_frames,
            future_frames,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoProcessTransform {
    pub source_rectangle: Rect,
    pub destination_rectangle: Rect,
    pub orientation: i32,
}

impl VideoProcessTransform {
    fn encode(&self, writer: &mut Writer) {
        self.source_rectangle.encode(writer);
        self.destination_rectangle.encode(writer);
        writer.i32(self.orientation);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            source_rectangle: Rect::decode(reader)?,
            destination_rectangle: Rect::decode(reader)?,
            orientation: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoProcessInputRate {
    pub output_index: u32,
    pub input_frame_or_field: u32,
}

impl VideoProcessInputRate {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.output_index);
        writer.u32(self.input_frame_or_field);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            output_index: reader.u32()?,
            input_frame_or_field: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoProcessAlphaBlending {
    pub enable: bool,
    pub alpha: f32,
}

impl VideoProcessAlphaBlending {
    fn encode(self, writer: &mut Writer) {
        writer.bool(self.enable);
        writer.f32(self.alpha);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            enable: reader.bool()?,
            alpha: reader.f32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoLutTransform {
    pub configuration: VideoLutTransformConfiguration,
    pub update_flags: u32,
    pub csc_matrix: [[f32; 3]; 4],
    pub transform_1dlut: Option<ObjectId>,
    pub subresource_1dlut: u32,
    pub input_spacing_1dlut: Option<ObjectId>,
    pub subresource_input_spacing_1dlut: u32,
    pub transform_3dlut: Option<ObjectId>,
}

impl VideoLutTransform {
    fn encode(&self, writer: &mut Writer) {
        self.configuration.encode(writer);
        writer.u32(self.update_flags);
        for row in self.csc_matrix {
            for component in row {
                writer.f32(component);
            }
        }
        put_option_object(writer, self.transform_1dlut);
        writer.u32(self.subresource_1dlut);
        put_option_object(writer, self.input_spacing_1dlut);
        writer.u32(self.subresource_input_spacing_1dlut);
        put_option_object(writer, self.transform_3dlut);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let configuration = VideoLutTransformConfiguration::decode(reader)?;
        let update_flags = reader.u32()?;
        let mut csc_matrix = [[0.0f32; 3]; 4];
        for row in &mut csc_matrix {
            for component in row {
                *component = reader.f32()?;
            }
        }
        Ok(Self {
            configuration,
            update_flags,
            csc_matrix,
            transform_1dlut: get_option_object(reader)?,
            subresource_1dlut: reader.u32()?,
            input_spacing_1dlut: get_option_object(reader)?,
            subresource_input_spacing_1dlut: reader.u32()?,
            transform_3dlut: get_option_object(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoProcessInputArguments {
    pub streams: [VideoProcessInputStream; 2],
    pub transform: VideoProcessTransform,
    pub flags: u32,
    pub rate: VideoProcessInputRate,
    pub filter_levels: [i32; 32],
    pub alpha_blending: VideoProcessAlphaBlending,
    pub field_type: i32,
    pub lut: Option<VideoLutTransform>,
}

impl VideoProcessInputArguments {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        for stream in &self.streams {
            stream.encode(writer)?;
        }
        self.transform.encode(writer);
        writer.u32(self.flags);
        self.rate.encode(writer);
        for level in self.filter_levels {
            writer.i32(level);
        }
        self.alpha_blending.encode(writer);
        writer.i32(self.field_type);
        match &self.lut {
            Some(lut) => {
                writer.bool(true);
                lut.encode(writer);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let first = VideoProcessInputStream::decode(reader)?;
        let second = VideoProcessInputStream::decode(reader)?;
        let transform = VideoProcessTransform::decode(reader)?;
        let flags = reader.u32()?;
        let rate = VideoProcessInputRate::decode(reader)?;
        let mut filter_levels = [0i32; 32];
        for level in &mut filter_levels {
            *level = reader.i32()?;
        }
        let alpha_blending = VideoProcessAlphaBlending::decode(reader)?;
        let field_type = reader.i32()?;
        let lut = if reader.bool()? {
            Some(VideoLutTransform::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            streams: [first, second],
            transform,
            flags,
            rate,
            filter_levels,
            alpha_blending,
            field_type,
            lut,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoProcessOutputArguments {
    pub streams: [VideoProcessSubresource; 2],
    pub target_rectangle: Rect,
}

impl VideoProcessOutputArguments {
    fn encode(&self, writer: &mut Writer) {
        for stream in &self.streams {
            stream.encode(writer);
        }
        self.target_rectangle.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let first = VideoProcessSubresource::decode(reader)?;
        let second = VideoProcessSubresource::decode(reader)?;
        Ok(Self {
            streams: [first, second],
            target_rectangle: Rect::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoMotionEstimatorInput {
    pub input_texture: Option<ObjectId>,
    pub input_subresource: u32,
    pub reference_texture: Option<ObjectId>,
    pub reference_subresource: u32,
    pub hint_heap: Option<ObjectId>,
}

impl VideoMotionEstimatorInput {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.input_texture);
        writer.u32(self.input_subresource);
        put_option_object(writer, self.reference_texture);
        writer.u32(self.reference_subresource);
        put_option_object(writer, self.hint_heap);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            input_texture: get_option_object(reader)?,
            input_subresource: reader.u32()?,
            reference_texture: get_option_object(reader)?,
            reference_subresource: reader.u32()?,
            hint_heap: get_option_object(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoMotionEstimatorOutput {
    pub motion_vector_heap: Option<ObjectId>,
}

impl VideoMotionEstimatorOutput {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.motion_vector_heap);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            motion_vector_heap: get_option_object(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoResourceCoordinate {
    pub x: u64,
    pub y: u32,
    pub z: u32,
    pub subresource: u32,
}

impl VideoResourceCoordinate {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.x);
        writer.u32(self.y);
        writer.u32(self.z);
        writer.u32(self.subresource);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            x: reader.u64()?,
            y: reader.u32()?,
            z: reader.u32()?,
            subresource: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoResolveMotionVectorHeapInput {
    pub motion_vector_heap: Option<ObjectId>,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

impl VideoResolveMotionVectorHeapInput {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.motion_vector_heap);
        writer.u32(self.pixel_width);
        writer.u32(self.pixel_height);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            motion_vector_heap: get_option_object(reader)?,
            pixel_width: reader.u32()?,
            pixel_height: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoResolveMotionVectorHeapOutput {
    pub motion_vector_texture: Option<ObjectId>,
    pub coordinate: VideoResourceCoordinate,
}

impl VideoResolveMotionVectorHeapOutput {
    fn encode(&self, writer: &mut Writer) {
        put_option_object(writer, self.motion_vector_texture);
        self.coordinate.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            motion_vector_texture: get_option_object(reader)?,
            coordinate: VideoResourceCoordinate::decode(reader)?,
        })
    }
}

fn get_guid(reader: &mut Reader<'_>) -> Result<[u8; 16]> {
    let bytes = reader.slice(16)?;
    let mut guid = [0u8; 16];
    guid.copy_from_slice(bytes);
    Ok(guid)
}

pub fn encode_object(object: &VideoObject, writer: &mut Writer) -> Result<()> {
    object.encode(writer)
}

pub fn decode_object(reader: &mut Reader<'_>) -> Result<VideoObject> {
    VideoObject::decode(reader)
}

pub fn encode_decode_input(input: &VideoDecodeInputArguments, writer: &mut Writer) -> Result<()> {
    input.encode(writer)
}

pub fn decode_decode_input(reader: &mut Reader<'_>) -> Result<VideoDecodeInputArguments> {
    VideoDecodeInputArguments::decode(reader)
}

pub fn encode_decode_output(
    output: &VideoDecodeOutputArguments,
    writer: &mut Writer,
) -> Result<()> {
    output.encode(writer)
}

pub fn decode_decode_output(reader: &mut Reader<'_>) -> Result<VideoDecodeOutputArguments> {
    VideoDecodeOutputArguments::decode(reader)
}

pub fn encode_process_input(input: &VideoProcessInputArguments, writer: &mut Writer) -> Result<()> {
    input.encode(writer)
}

pub fn decode_process_input(reader: &mut Reader<'_>) -> Result<VideoProcessInputArguments> {
    VideoProcessInputArguments::decode(reader)
}

pub fn encode_process_output(
    output: &VideoProcessOutputArguments,
    writer: &mut Writer,
) -> Result<()> {
    output.encode(writer);
    Ok(())
}

pub fn decode_process_output(reader: &mut Reader<'_>) -> Result<VideoProcessOutputArguments> {
    VideoProcessOutputArguments::decode(reader)
}

pub fn encode_motion_input(input: &VideoMotionEstimatorInput, writer: &mut Writer) {
    input.encode(writer);
}

pub fn decode_motion_input(reader: &mut Reader<'_>) -> Result<VideoMotionEstimatorInput> {
    VideoMotionEstimatorInput::decode(reader)
}

pub fn encode_motion_output(output: &VideoMotionEstimatorOutput, writer: &mut Writer) {
    output.encode(writer);
}

pub fn decode_motion_output(reader: &mut Reader<'_>) -> Result<VideoMotionEstimatorOutput> {
    VideoMotionEstimatorOutput::decode(reader)
}

pub fn encode_resolve_motion_input(input: &VideoResolveMotionVectorHeapInput, writer: &mut Writer) {
    input.encode(writer);
}

pub fn decode_resolve_motion_input(
    reader: &mut Reader<'_>,
) -> Result<VideoResolveMotionVectorHeapInput> {
    VideoResolveMotionVectorHeapInput::decode(reader)
}

pub fn encode_resolve_motion_output(
    output: &VideoResolveMotionVectorHeapOutput,
    writer: &mut Writer,
) {
    output.encode(writer);
}

pub fn decode_resolve_motion_output(
    reader: &mut Reader<'_>,
) -> Result<VideoResolveMotionVectorHeapOutput> {
    VideoResolveMotionVectorHeapOutput::decode(reader)
}

pub fn encode_input_desc(desc: &VideoProcessInputStreamDesc, writer: &mut Writer) {
    desc.encode(writer);
}

pub fn decode_input_desc(reader: &mut Reader<'_>) -> Result<VideoProcessInputStreamDesc> {
    VideoProcessInputStreamDesc::decode(reader)
}

pub fn encode_output_desc(desc: &VideoProcessOutputStreamDesc, writer: &mut Writer) {
    desc.encode(writer);
}

pub fn decode_output_desc(reader: &mut Reader<'_>) -> Result<VideoProcessOutputStreamDesc> {
    VideoProcessOutputStreamDesc::decode(reader)
}
