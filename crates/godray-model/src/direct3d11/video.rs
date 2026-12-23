use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::direct3d::Rect;
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rational {
    pub numerator: u32,
    pub denominator: u32,
}

impl Rational {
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
pub struct VideoSize {
    pub width: i32,
    pub height: i32,
}

impl VideoSize {
    fn encode(self, writer: &mut Writer) {
        writer.i32(self.width);
        writer.i32(self.height);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.i32()?,
            height: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoSampleDesc {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub color_space: i32,
}

impl VideoSampleDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.format);
        writer.i32(self.color_space);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            height: reader.u32()?,
            format: reader.u32()?,
            color_space: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSubSampleMappingBlock {
    pub clear_size: u32,
    pub encrypted_size: u32,
}

impl VideoSubSampleMappingBlock {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.clear_size);
        writer.u32(self.encrypted_size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            clear_size: reader.u32()?,
            encrypted_size: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecoderBufferDesc1 {
    pub buffer_type: i32,
    pub data_offset: u32,
    pub data_size: u32,
    pub iv: Vec<u8>,
    pub sub_sample_mapping: Vec<VideoSubSampleMappingBlock>,
}

impl VideoDecoderBufferDesc1 {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.i32(self.buffer_type);
        writer.u32(self.data_offset);
        writer.u32(self.data_size);
        writer.count(self.iv.len())?;
        writer.bytes(&self.iv);
        writer.count(self.sub_sample_mapping.len())?;
        for block in &self.sub_sample_mapping {
            block.encode(writer);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer_type: reader.i32()?,
            data_offset: reader.u32()?,
            data_size: reader.u32()?,
            iv: reader.bytes()?,
            sub_sample_mapping: crate::codec::get_vec(reader, VideoSubSampleMappingBlock::decode)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecoderBufferDesc2 {
    pub desc1: VideoDecoderBufferDesc1,
    pub encrypted_stripe_blocks: u32,
    pub clear_stripe_blocks: u32,
}

impl VideoDecoderBufferDesc2 {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.desc1.encode(writer)?;
        writer.u32(self.encrypted_stripe_blocks);
        writer.u32(self.clear_stripe_blocks);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            desc1: VideoDecoderBufferDesc1::decode(reader)?,
            encrypted_stripe_blocks: reader.u32()?,
            clear_stripe_blocks: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecoderBuffer1 {
    pub desc: VideoDecoderBufferDesc1,
    pub contents: Vec<u8>,
}

impl VideoDecoderBuffer1 {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.desc.encode(writer)?;
        writer.count(self.contents.len())?;
        writer.bytes(&self.contents);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            desc: VideoDecoderBufferDesc1::decode(reader)?,
            contents: reader.bytes()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecoderBuffer2 {
    pub desc: VideoDecoderBufferDesc2,
    pub contents: Vec<u8>,
}

impl VideoDecoderBuffer2 {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.desc.encode(writer)?;
        writer.count(self.contents.len())?;
        writer.bytes(&self.contents);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            desc: VideoDecoderBufferDesc2::decode(reader)?,
            contents: reader.bytes()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecoderExtension {
    pub function: u32,
    pub input: Vec<u8>,
    pub output_size: u32,
    pub resources: Vec<Option<ObjectId>>,
}

impl VideoDecoderExtension {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.function);
        writer.count(self.input.len())?;
        writer.bytes(&self.input);
        writer.u32(self.output_size);
        writer.count(self.resources.len())?;
        for resource in &self.resources {
            put_option(writer, *resource);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            function: reader.u32()?,
            input: reader.bytes()?,
            output_size: reader.u32()?,
            resources: crate::codec::get_vec(reader, get_option)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoDecoderDesc {
    pub guid: [u8; 16],
    pub sample_width: u32,
    pub sample_height: u32,
    pub output_format: u32,
}

impl VideoDecoderDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.bytes(&self.guid);
        writer.u32(self.sample_width);
        writer.u32(self.sample_height);
        writer.u32(self.output_format);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let guid = get_guid(reader)?;
        Ok(Self {
            guid,
            sample_width: reader.u32()?,
            sample_height: reader.u32()?,
            output_format: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoDecoderConfig {
    pub bitstream_encryption: [u8; 16],
    pub mb_control_encryption: [u8; 16],
    pub residual_difference_encryption: [u8; 16],
    pub bitstream_raw: u32,
    pub mb_control_raster_order: u32,
    pub residual_difference_host: u32,
    pub spatial_residual8: u32,
    pub residual8_subtraction: u32,
    pub spatial_host8_or9_clipping: u32,
    pub spatial_residual_interleaved: u32,
    pub intra_residual_unsigned: u32,
    pub residual_difference_accelerator: u32,
    pub host_inverse_scan: u32,
    pub specific_idct: u32,
    pub grouped_coefficients: u32,
    pub min_render_target_buff_count: u16,
    pub decoder_specific: u16,
}

impl VideoDecoderConfig {
    fn encode(&self, writer: &mut Writer) {
        writer.bytes(&self.bitstream_encryption);
        writer.bytes(&self.mb_control_encryption);
        writer.bytes(&self.residual_difference_encryption);
        writer.u32(self.bitstream_raw);
        writer.u32(self.mb_control_raster_order);
        writer.u32(self.residual_difference_host);
        writer.u32(self.spatial_residual8);
        writer.u32(self.residual8_subtraction);
        writer.u32(self.spatial_host8_or9_clipping);
        writer.u32(self.spatial_residual_interleaved);
        writer.u32(self.intra_residual_unsigned);
        writer.u32(self.residual_difference_accelerator);
        writer.u32(self.host_inverse_scan);
        writer.u32(self.specific_idct);
        writer.u32(self.grouped_coefficients);
        writer.u16(self.min_render_target_buff_count);
        writer.u16(self.decoder_specific);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            bitstream_encryption: get_guid(reader)?,
            mb_control_encryption: get_guid(reader)?,
            residual_difference_encryption: get_guid(reader)?,
            bitstream_raw: reader.u32()?,
            mb_control_raster_order: reader.u32()?,
            residual_difference_host: reader.u32()?,
            spatial_residual8: reader.u32()?,
            residual8_subtraction: reader.u32()?,
            spatial_host8_or9_clipping: reader.u32()?,
            spatial_residual_interleaved: reader.u32()?,
            intra_residual_unsigned: reader.u32()?,
            residual_difference_accelerator: reader.u32()?,
            host_inverse_scan: reader.u32()?,
            specific_idct: reader.u32()?,
            grouped_coefficients: reader.u32()?,
            min_render_target_buff_count: reader.u16()?,
            decoder_specific: reader.u16()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorContentDesc {
    pub input_frame_format: i32,
    pub input_frame_rate: Rational,
    pub input_width: u32,
    pub input_height: u32,
    pub output_frame_rate: Rational,
    pub output_width: u32,
    pub output_height: u32,
    pub usage: i32,
}

impl VideoProcessorContentDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.i32(self.input_frame_format);
        self.input_frame_rate.encode(writer);
        writer.u32(self.input_width);
        writer.u32(self.input_height);
        self.output_frame_rate.encode(writer);
        writer.u32(self.output_width);
        writer.u32(self.output_height);
        writer.i32(self.usage);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            input_frame_format: reader.i32()?,
            input_frame_rate: Rational::decode(reader)?,
            input_width: reader.u32()?,
            input_height: reader.u32()?,
            output_frame_rate: Rational::decode(reader)?,
            output_width: reader.u32()?,
            output_height: reader.u32()?,
            usage: reader.i32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoDecoderOutputViewDesc {
    pub decode_profile: [u8; 16],
    pub view_dimension: i32,
    pub array_slice: u32,
}

impl VideoDecoderOutputViewDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.bytes(&self.decode_profile);
        writer.i32(self.view_dimension);
        writer.u32(self.array_slice);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            decode_profile: get_guid(reader)?,
            view_dimension: reader.i32()?,
            array_slice: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorInputViewDesc {
    pub fourcc: u32,
    pub view_dimension: i32,
    pub mip_slice: u32,
    pub array_slice: u32,
}

impl VideoProcessorInputViewDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.fourcc);
        writer.i32(self.view_dimension);
        writer.u32(self.mip_slice);
        writer.u32(self.array_slice);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            fourcc: reader.u32()?,
            view_dimension: reader.i32()?,
            mip_slice: reader.u32()?,
            array_slice: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorOutputViewDesc {
    pub view_dimension: i32,
    pub mip_slice: u32,
    pub first_array_slice: u32,
    pub array_size: u32,
}

impl VideoProcessorOutputViewDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.i32(self.view_dimension);
        writer.u32(self.mip_slice);
        writer.u32(self.first_array_slice);
        writer.u32(self.array_size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            view_dimension: reader.i32()?,
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VideoObject {
    Decoder {
        desc: VideoDecoderDesc,
        config: VideoDecoderConfig,
    },
    ProcessorEnumerator(VideoProcessorContentDesc),
    Processor {
        enumerator: ObjectId,
        rate_conversion_index: u32,
    },
    DecoderOutputView {
        resource: ObjectId,
        desc: VideoDecoderOutputViewDesc,
    },
    ProcessorInputView {
        resource: ObjectId,
        enumerator: ObjectId,
        desc: VideoProcessorInputViewDesc,
    },
    ProcessorOutputView {
        resource: ObjectId,
        enumerator: ObjectId,
        desc: VideoProcessorOutputViewDesc,
    },
    CryptoSession {
        crypto_type: [u8; 16],
        decoder_profile: Option<[u8; 16]>,
        key_exchange_type: [u8; 16],
    },
    AuthenticatedChannel {
        channel_type: i32,
    },
}

impl VideoObject {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Decoder { .. } => "video decoder",
            Self::ProcessorEnumerator(_) => "video processor enumerator",
            Self::Processor { .. } => "video processor",
            Self::DecoderOutputView { .. } => "video decoder output view",
            Self::ProcessorInputView { .. } => "video processor input view",
            Self::ProcessorOutputView { .. } => "video processor output view",
            Self::CryptoSession { .. } => "video crypto session",
            Self::AuthenticatedChannel { .. } => "video authenticated channel",
        }
    }

    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Decoder { desc, config } => {
                writer.u8(0);
                desc.encode(writer);
                config.encode(writer);
            }
            Self::ProcessorEnumerator(desc) => {
                writer.u8(1);
                desc.encode(writer);
            }
            Self::Processor {
                enumerator,
                rate_conversion_index,
            } => {
                writer.u8(2);
                writer.u32(enumerator.raw());
                writer.u32(*rate_conversion_index);
            }
            Self::DecoderOutputView { resource, desc } => {
                writer.u8(3);
                writer.u32(resource.raw());
                desc.encode(writer);
            }
            Self::ProcessorInputView {
                resource,
                enumerator,
                desc,
            } => {
                writer.u8(4);
                writer.u32(resource.raw());
                writer.u32(enumerator.raw());
                desc.encode(writer);
            }
            Self::ProcessorOutputView {
                resource,
                enumerator,
                desc,
            } => {
                writer.u8(5);
                writer.u32(resource.raw());
                writer.u32(enumerator.raw());
                desc.encode(writer);
            }
            Self::CryptoSession {
                crypto_type,
                decoder_profile,
                key_exchange_type,
            } => {
                writer.u8(6);
                writer.bytes(crypto_type);
                match decoder_profile {
                    Some(profile) => {
                        writer.bool(true);
                        writer.bytes(profile);
                    }
                    None => writer.bool(false),
                }
                writer.bytes(key_exchange_type);
            }
            Self::AuthenticatedChannel { channel_type } => {
                writer.u8(7);
                writer.i32(*channel_type);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        let object = match tag {
            0 => Self::Decoder {
                desc: VideoDecoderDesc::decode(reader)?,
                config: VideoDecoderConfig::decode(reader)?,
            },
            1 => Self::ProcessorEnumerator(VideoProcessorContentDesc::decode(reader)?),
            2 => Self::Processor {
                enumerator: ObjectId::from_raw(reader.u32()?),
                rate_conversion_index: reader.u32()?,
            },
            3 => Self::DecoderOutputView {
                resource: ObjectId::from_raw(reader.u32()?),
                desc: VideoDecoderOutputViewDesc::decode(reader)?,
            },
            4 => Self::ProcessorInputView {
                resource: ObjectId::from_raw(reader.u32()?),
                enumerator: ObjectId::from_raw(reader.u32()?),
                desc: VideoProcessorInputViewDesc::decode(reader)?,
            },
            5 => Self::ProcessorOutputView {
                resource: ObjectId::from_raw(reader.u32()?),
                enumerator: ObjectId::from_raw(reader.u32()?),
                desc: VideoProcessorOutputViewDesc::decode(reader)?,
            },
            6 => {
                let crypto_type = get_guid(reader)?;
                let decoder_profile = if reader.bool()? {
                    Some(get_guid(reader)?)
                } else {
                    None
                };
                let key_exchange_type = get_guid(reader)?;
                Self::CryptoSession {
                    crypto_type,
                    decoder_profile,
                    key_exchange_type,
                }
            }
            7 => Self::AuthenticatedChannel {
                channel_type: reader.i32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "direct3d11 video object",
                    value: u32::from(value),
                });
            }
        };
        Ok(object)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoProcessorStream {
    pub enable: bool,
    pub output_index: u32,
    pub input_frame_or_field: u32,
    pub past_frames: Vec<ObjectId>,
    pub input_surface: Option<ObjectId>,
    pub future_frames: Vec<ObjectId>,
    pub past_frames_right: Vec<ObjectId>,
    pub input_surface_right: Option<ObjectId>,
    pub future_frames_right: Vec<ObjectId>,
}

impl VideoProcessorStream {
    pub fn view_ids(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.past_frames
            .iter()
            .chain(self.future_frames.iter())
            .chain(self.past_frames_right.iter())
            .chain(self.future_frames_right.iter())
            .copied()
            .chain(self.input_surface)
            .chain(self.input_surface_right)
    }

    fn encode(&self, writer: &mut Writer) {
        writer.bool(self.enable);
        writer.u32(self.output_index);
        writer.u32(self.input_frame_or_field);
        put_object_list(writer, &self.past_frames);
        put_option(writer, self.input_surface);
        put_object_list(writer, &self.future_frames);
        put_object_list(writer, &self.past_frames_right);
        put_option(writer, self.input_surface_right);
        put_object_list(writer, &self.future_frames_right);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            enable: reader.bool()?,
            output_index: reader.u32()?,
            input_frame_or_field: reader.u32()?,
            past_frames: get_object_list(reader)?,
            input_surface: get_option(reader)?,
            future_frames: get_object_list(reader)?,
            past_frames_right: get_object_list(reader)?,
            input_surface_right: get_option(reader)?,
            future_frames_right: get_object_list(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoColor {
    pub components: [f32; 4],
}

impl VideoColor {
    fn encode(self, writer: &mut Writer) {
        for component in self.components {
            writer.f32(component);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            components: [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?],
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncryptedBlockInfo {
    pub encrypted_bytes_at_beginning: u32,
    pub bytes_in_skip_pattern: u32,
    pub bytes_in_encrypt_pattern: u32,
}

impl EncryptedBlockInfo {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.u32(self.encrypted_bytes_at_beginning);
        writer.u32(self.bytes_in_skip_pattern);
        writer.u32(self.bytes_in_encrypt_pattern);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            encrypted_bytes_at_beginning: reader.u32()?,
            bytes_in_skip_pattern: reader.u32()?,
            bytes_in_encrypt_pattern: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecoderBufferDesc {
    pub buffer_type: i32,
    pub buffer_index: u32,
    pub data_offset: u32,
    pub data_size: u32,
    pub first_mb_address: u32,
    pub mbs_in_buffer: u32,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub reserved_bits: u32,
    pub iv: Vec<u8>,
    pub partial_encryption: bool,
    pub encrypted_block_info: EncryptedBlockInfo,
}

impl VideoDecoderBufferDesc {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.i32(self.buffer_type);
        writer.u32(self.buffer_index);
        writer.u32(self.data_offset);
        writer.u32(self.data_size);
        writer.u32(self.first_mb_address);
        writer.u32(self.mbs_in_buffer);
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.stride);
        writer.u32(self.reserved_bits);
        writer.count(self.iv.len())?;
        writer.bytes(&self.iv);
        writer.bool(self.partial_encryption);
        self.encrypted_block_info.encode(writer);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer_type: reader.i32()?,
            buffer_index: reader.u32()?,
            data_offset: reader.u32()?,
            data_size: reader.u32()?,
            first_mb_address: reader.u32()?,
            mbs_in_buffer: reader.u32()?,
            width: reader.u32()?,
            height: reader.u32()?,
            stride: reader.u32()?,
            reserved_bits: reader.u32()?,
            iv: reader.bytes()?,
            partial_encryption: reader.bool()?,
            encrypted_block_info: EncryptedBlockInfo::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDecoderBuffer {
    pub desc: VideoDecoderBufferDesc,
    pub contents: Vec<u8>,
}

impl VideoDecoderBuffer {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.desc.encode(writer)?;
        writer.count(self.contents.len())?;
        writer.bytes(&self.contents);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let desc = VideoDecoderBufferDesc::decode(reader)?;
        let contents = reader.bytes()?;
        Ok(Self { desc, contents })
    }
}

fn get_guid(reader: &mut Reader<'_>) -> Result<[u8; 16]> {
    let bytes = reader.slice(16)?;
    let mut guid = [0u8; 16];
    guid.copy_from_slice(bytes);
    Ok(guid)
}

fn put_option(writer: &mut Writer, value: Option<ObjectId>) {
    match value {
        Some(id) => {
            writer.bool(true);
            writer.u32(id.raw());
        }
        None => writer.bool(false),
    }
}

fn get_option(reader: &mut Reader<'_>) -> Result<Option<ObjectId>> {
    Ok(if reader.bool()? {
        Some(ObjectId::from_raw(reader.u32()?))
    } else {
        None
    })
}

fn put_object_list(writer: &mut Writer, values: &[ObjectId]) {
    writer.count(values.len()).expect("value list fits");
    for value in values {
        writer.u32(value.raw());
    }
}

fn get_object_list(reader: &mut Reader<'_>) -> Result<Vec<ObjectId>> {
    crate::codec::get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))
}

pub fn encode_rect(writer: &mut Writer, rect: Option<Rect>) {
    match rect {
        Some(rect) => {
            writer.bool(true);
            rect.encode(writer);
        }
        None => writer.bool(false),
    }
}

pub fn decode_rect(reader: &mut Reader<'_>) -> Result<Option<Rect>> {
    Ok(if reader.bool()? {
        Some(Rect::decode(reader)?)
    } else {
        None
    })
}

pub fn encode_optional_rational(writer: &mut Writer, value: Option<Rational>) {
    match value {
        Some(value) => {
            writer.bool(true);
            value.encode(writer);
        }
        None => writer.bool(false),
    }
}

pub fn decode_optional_rational(reader: &mut Reader<'_>) -> Result<Option<Rational>> {
    Ok(if reader.bool()? {
        Some(Rational::decode(reader)?)
    } else {
        None
    })
}

pub fn encode_size(writer: &mut Writer, size: VideoSize) {
    size.encode(writer);
}

pub fn decode_size(reader: &mut Reader<'_>) -> Result<VideoSize> {
    VideoSize::decode(reader)
}

pub fn encode_color(writer: &mut Writer, color: VideoColor) {
    color.encode(writer);
}

pub fn decode_color(reader: &mut Reader<'_>) -> Result<VideoColor> {
    VideoColor::decode(reader)
}

pub fn encode_stream(writer: &mut Writer, stream: &VideoProcessorStream) {
    stream.encode(writer);
}

pub fn decode_stream(reader: &mut Reader<'_>) -> Result<VideoProcessorStream> {
    VideoProcessorStream::decode(reader)
}

pub fn encode_buffer(writer: &mut Writer, buffer: &VideoDecoderBuffer) -> Result<()> {
    buffer.encode(writer)
}

pub fn decode_buffer(reader: &mut Reader<'_>) -> Result<VideoDecoderBuffer> {
    VideoDecoderBuffer::decode(reader)
}

pub fn decode_object(reader: &mut Reader<'_>) -> Result<VideoObject> {
    VideoObject::decode(reader)
}

pub fn encode_sample_desc(writer: &mut Writer, desc: VideoSampleDesc) {
    desc.encode(writer);
}

pub fn decode_sample_desc(reader: &mut Reader<'_>) -> Result<VideoSampleDesc> {
    VideoSampleDesc::decode(reader)
}

pub fn encode_buffer1(writer: &mut Writer, buffer: &VideoDecoderBuffer1) -> Result<()> {
    buffer.encode(writer)
}

pub fn decode_buffer1(reader: &mut Reader<'_>) -> Result<VideoDecoderBuffer1> {
    VideoDecoderBuffer1::decode(reader)
}

pub fn encode_buffer2(writer: &mut Writer, buffer: &VideoDecoderBuffer2) -> Result<()> {
    buffer.encode(writer)
}

pub fn decode_buffer2(reader: &mut Reader<'_>) -> Result<VideoDecoderBuffer2> {
    VideoDecoderBuffer2::decode(reader)
}

pub fn encode_decoder_extension(
    writer: &mut Writer,
    extension: &VideoDecoderExtension,
) -> Result<()> {
    extension.encode(writer)
}

pub fn decode_decoder_extension(reader: &mut Reader<'_>) -> Result<VideoDecoderExtension> {
    VideoDecoderExtension::decode(reader)
}

pub fn encode_encrypted_block_info(writer: &mut Writer, info: EncryptedBlockInfo) {
    info.encode(writer);
}

pub fn decode_encrypted_block_info(reader: &mut Reader<'_>) -> Result<EncryptedBlockInfo> {
    EncryptedBlockInfo::decode(reader)
}

pub fn encode_object(writer: &mut Writer, object: &VideoObject) {
    object.encode(writer);
}
