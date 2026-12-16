use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_option_u32, put_option_u32};
use crate::error::{Error, Result};

fn put_option_object(writer: &mut Writer, value: Option<ObjectId>) {
    match value {
        Some(id) => {
            writer.bool(true);
            writer.u32(id.raw());
        }
        None => writer.bool(false),
    }
}

fn get_option_object(reader: &mut Reader<'_>) -> Result<Option<ObjectId>> {
    Ok(if reader.bool()? {
        Some(ObjectId::from_raw(reader.u32()?))
    } else {
        None
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorAttachmentDesc {
    pub pixel_format: u32,
    pub blending_enabled: bool,
    pub source_rgb_blend_factor: u32,
    pub destination_rgb_blend_factor: u32,
    pub rgb_blend_operation: u32,
    pub source_alpha_blend_factor: u32,
    pub destination_alpha_blend_factor: u32,
    pub alpha_blend_operation: u32,
    pub write_mask: u64,
}

impl ColorAttachmentDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.pixel_format);
        writer.bool(self.blending_enabled);
        writer.u32(self.source_rgb_blend_factor);
        writer.u32(self.destination_rgb_blend_factor);
        writer.u32(self.rgb_blend_operation);
        writer.u32(self.source_alpha_blend_factor);
        writer.u32(self.destination_alpha_blend_factor);
        writer.u32(self.alpha_blend_operation);
        writer.u64(self.write_mask);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            pixel_format: reader.u32()?,
            blending_enabled: reader.bool()?,
            source_rgb_blend_factor: reader.u32()?,
            destination_rgb_blend_factor: reader.u32()?,
            rgb_blend_operation: reader.u32()?,
            source_alpha_blend_factor: reader.u32()?,
            destination_alpha_blend_factor: reader.u32()?,
            alpha_blend_operation: reader.u32()?,
            write_mask: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexAttributeDesc {
    pub format: u32,
    pub offset: u64,
    pub buffer_index: u32,
}

impl VertexAttributeDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.format);
        writer.u64(self.offset);
        writer.u32(self.buffer_index);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            offset: reader.u64()?,
            buffer_index: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexBufferLayoutDesc {
    pub stride: u64,
    pub step_function: u32,
    pub step_rate: u64,
}

impl VertexBufferLayoutDesc {
    pub const DEFAULT: Self = Self {
        stride: 0,
        step_function: 1,
        step_rate: 1,
    };

    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.stride);
        writer.u32(self.step_function);
        writer.u64(self.step_rate);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stride: reader.u64()?,
            step_function: reader.u32()?,
            step_rate: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VertexDescriptorDesc {
    pub attributes: Vec<Option<VertexAttributeDesc>>,
    pub layouts: Vec<VertexBufferLayoutDesc>,
}

impl VertexDescriptorDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.attributes.len())?;
        for attribute in &self.attributes {
            match attribute {
                Some(attribute) => {
                    writer.bool(true);
                    attribute.encode(writer);
                }
                None => writer.bool(false),
            }
        }
        writer.count(self.layouts.len())?;
        for layout in &self.layouts {
            layout.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let attribute_count = reader.count()?;
        let mut attributes = Vec::with_capacity(attribute_count.min(64));
        for _ in 0..attribute_count {
            attributes.push(if reader.bool()? {
                Some(VertexAttributeDesc::decode(reader)?)
            } else {
                None
            });
        }
        let layout_count = reader.count()?;
        let mut layouts = Vec::with_capacity(layout_count.min(64));
        for _ in 0..layout_count {
            layouts.push(VertexBufferLayoutDesc::decode(reader)?);
        }
        Ok(Self {
            attributes,
            layouts,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderPipelineDesc {
    pub vertex_function: ObjectId,
    pub fragment_function: Option<ObjectId>,
    pub vertex_descriptor: Option<VertexDescriptorDesc>,
    pub color_attachments: Vec<Option<ColorAttachmentDesc>>,
    pub depth_attachment_format: Option<u32>,
    pub stencil_attachment_format: Option<u32>,
    pub sample_count: u32,
    pub alpha_to_coverage_enabled: bool,
    pub rasterization_enabled: bool,
    pub input_primitive_topology: u32,
    pub support_indirect_command_buffers: bool,
}

impl RenderPipelineDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.vertex_function.raw());
        put_option_object(writer, self.fragment_function);
        match &self.vertex_descriptor {
            Some(descriptor) => {
                writer.bool(true);
                descriptor.encode(writer)?;
            }
            None => writer.bool(false),
        }
        writer.count(self.color_attachments.len())?;
        for attachment in &self.color_attachments {
            match attachment {
                Some(desc) => {
                    writer.bool(true);
                    desc.encode(writer);
                }
                None => writer.bool(false),
            }
        }
        put_option_u32(writer, self.depth_attachment_format);
        put_option_u32(writer, self.stencil_attachment_format);
        writer.u32(self.sample_count);
        writer.bool(self.alpha_to_coverage_enabled);
        writer.bool(self.rasterization_enabled);
        writer.u32(self.input_primitive_topology);
        writer.bool(self.support_indirect_command_buffers);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let vertex_function = ObjectId::from_raw(reader.u32()?);
        let fragment_function = get_option_object(reader)?;
        let vertex_descriptor = if reader.bool()? {
            Some(VertexDescriptorDesc::decode(reader)?)
        } else {
            None
        };
        let count = reader.count()?;
        let mut color_attachments = Vec::with_capacity(count.min(1 << 10));
        for _ in 0..count {
            color_attachments.push(if reader.bool()? {
                Some(ColorAttachmentDesc::decode(reader)?)
            } else {
                None
            });
        }
        Ok(Self {
            vertex_function,
            fragment_function,
            vertex_descriptor,
            color_attachments,
            depth_attachment_format: get_option_u32(reader)?,
            stencil_attachment_format: get_option_u32(reader)?,
            sample_count: reader.u32()?,
            alpha_to_coverage_enabled: reader.bool()?,
            rasterization_enabled: reader.bool()?,
            input_primitive_topology: reader.u32()?,
            support_indirect_command_buffers: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComputePipelineDesc {
    pub function: ObjectId,
}

impl ComputePipelineDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.function.raw());
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            function: ObjectId::from_raw(reader.u32()?),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StencilDesc {
    pub stencil_compare_function: u32,
    pub stencil_failure_operation: u32,
    pub depth_failure_operation: u32,
    pub depth_stencil_pass_operation: u32,
    pub read_mask: u32,
    pub write_mask: u32,
}

impl StencilDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.stencil_compare_function);
        writer.u32(self.stencil_failure_operation);
        writer.u32(self.depth_failure_operation);
        writer.u32(self.depth_stencil_pass_operation);
        writer.u32(self.read_mask);
        writer.u32(self.write_mask);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stencil_compare_function: reader.u32()?,
            stencil_failure_operation: reader.u32()?,
            depth_failure_operation: reader.u32()?,
            depth_stencil_pass_operation: reader.u32()?,
            read_mask: reader.u32()?,
            write_mask: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthStencilDesc {
    pub depth_compare_function: u32,
    pub depth_write_enabled: bool,
    pub front: StencilDesc,
    pub back: StencilDesc,
}

impl DepthStencilDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.depth_compare_function);
        writer.bool(self.depth_write_enabled);
        self.front.encode(writer);
        self.back.encode(writer);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            depth_compare_function: reader.u32()?,
            depth_write_enabled: reader.bool()?,
            front: StencilDesc::decode(reader)?,
            back: StencilDesc::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerDesc {
    pub min_filter: u32,
    pub mag_filter: u32,
    pub mip_filter: u32,
    pub max_anisotropy: u32,
    pub s_address_mode: u32,
    pub t_address_mode: u32,
    pub r_address_mode: u32,
    pub border_color: u32,
    pub reduction_mode: u32,
    pub normalized_coordinates: bool,
    pub lod_min_clamp: f32,
    pub lod_max_clamp: f32,
    pub lod_average: bool,
    pub lod_bias: f32,
    pub compare_function: u32,
    pub support_argument_buffers: bool,
}

impl SamplerDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.min_filter);
        writer.u32(self.mag_filter);
        writer.u32(self.mip_filter);
        writer.u32(self.max_anisotropy);
        writer.u32(self.s_address_mode);
        writer.u32(self.t_address_mode);
        writer.u32(self.r_address_mode);
        writer.u32(self.border_color);
        writer.u32(self.reduction_mode);
        writer.bool(self.normalized_coordinates);
        writer.f32(self.lod_min_clamp);
        writer.f32(self.lod_max_clamp);
        writer.bool(self.lod_average);
        writer.f32(self.lod_bias);
        writer.u32(self.compare_function);
        writer.bool(self.support_argument_buffers);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            min_filter: reader.u32()?,
            mag_filter: reader.u32()?,
            mip_filter: reader.u32()?,
            max_anisotropy: reader.u32()?,
            s_address_mode: reader.u32()?,
            t_address_mode: reader.u32()?,
            r_address_mode: reader.u32()?,
            border_color: reader.u32()?,
            reduction_mode: reader.u32()?,
            normalized_coordinates: reader.bool()?,
            lod_min_clamp: reader.f32()?,
            lod_max_clamp: reader.f32()?,
            lod_average: reader.bool()?,
            lod_bias: reader.f32()?,
            compare_function: reader.u32()?,
            support_argument_buffers: reader.bool()?,
        })
    }
}

pub fn encode_option_object(writer: &mut Writer, value: Option<ObjectId>) {
    put_option_object(writer, value);
}

pub fn decode_option_object(reader: &mut Reader<'_>) -> Result<Option<ObjectId>> {
    get_option_object(reader)
}

pub fn unknown_tag(kind: &'static str, value: u8) -> Error {
    Error::UnknownTag {
        kind,
        value: u32::from(value),
    }
}
