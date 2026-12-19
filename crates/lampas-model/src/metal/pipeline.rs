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

pub const PIXEL_FORMAT_UNSPECIALIZED: u32 = 263;
pub const BLEND_STATE_DISABLED: u32 = 0;
pub const BLEND_STATE_ENABLED: u32 = 1;
pub const BLEND_STATE_UNSPECIALIZED: u32 = 2;
pub const BLEND_FACTOR_UNSPECIALIZED: u32 = 19;
pub const BLEND_OPERATION_UNSPECIALIZED: u32 = 5;
pub const WRITE_MASK_UNSPECIALIZED: u64 = 0x10;

fn put_option_u64(writer: &mut Writer, value: Option<u64>) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.u64(value);
        }
        None => writer.bool(false),
    }
}

fn get_option_u64(reader: &mut Reader<'_>) -> Result<Option<u64>> {
    Ok(if reader.bool()? {
        Some(reader.u64()?)
    } else {
        None
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorAttachmentSpecialization {
    pub pixel_format: Option<u32>,
    pub blending_state: Option<u32>,
    pub source_rgb_blend_factor: Option<u32>,
    pub destination_rgb_blend_factor: Option<u32>,
    pub rgb_blend_operation: Option<u32>,
    pub source_alpha_blend_factor: Option<u32>,
    pub destination_alpha_blend_factor: Option<u32>,
    pub alpha_blend_operation: Option<u32>,
    pub write_mask: Option<u64>,
}

impl ColorAttachmentSpecialization {
    pub fn is_empty(&self) -> bool {
        self.pixel_format.is_none()
            && self.blending_state.is_none()
            && self.source_rgb_blend_factor.is_none()
            && self.destination_rgb_blend_factor.is_none()
            && self.rgb_blend_operation.is_none()
            && self.source_alpha_blend_factor.is_none()
            && self.destination_alpha_blend_factor.is_none()
            && self.alpha_blend_operation.is_none()
            && self.write_mask.is_none()
    }

    pub fn apply(&self, attachment: &mut ColorAttachmentDesc) {
        if let Some(value) = self.pixel_format {
            attachment.pixel_format = value;
        }
        if let Some(value) = self.blending_state {
            attachment.blending_state = value;
        }
        if let Some(value) = self.source_rgb_blend_factor {
            attachment.source_rgb_blend_factor = value;
        }
        if let Some(value) = self.destination_rgb_blend_factor {
            attachment.destination_rgb_blend_factor = value;
        }
        if let Some(value) = self.rgb_blend_operation {
            attachment.rgb_blend_operation = value;
        }
        if let Some(value) = self.source_alpha_blend_factor {
            attachment.source_alpha_blend_factor = value;
        }
        if let Some(value) = self.destination_alpha_blend_factor {
            attachment.destination_alpha_blend_factor = value;
        }
        if let Some(value) = self.alpha_blend_operation {
            attachment.alpha_blend_operation = value;
        }
        if let Some(value) = self.write_mask {
            attachment.write_mask = value;
        }
    }

    fn encode(&self, writer: &mut Writer) {
        put_option_u32(writer, self.pixel_format);
        put_option_u32(writer, self.blending_state);
        put_option_u32(writer, self.source_rgb_blend_factor);
        put_option_u32(writer, self.destination_rgb_blend_factor);
        put_option_u32(writer, self.rgb_blend_operation);
        put_option_u32(writer, self.source_alpha_blend_factor);
        put_option_u32(writer, self.destination_alpha_blend_factor);
        put_option_u32(writer, self.alpha_blend_operation);
        put_option_u64(writer, self.write_mask);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            pixel_format: get_option_u32(reader)?,
            blending_state: get_option_u32(reader)?,
            source_rgb_blend_factor: get_option_u32(reader)?,
            destination_rgb_blend_factor: get_option_u32(reader)?,
            rgb_blend_operation: get_option_u32(reader)?,
            source_alpha_blend_factor: get_option_u32(reader)?,
            destination_alpha_blend_factor: get_option_u32(reader)?,
            alpha_blend_operation: get_option_u32(reader)?,
            write_mask: get_option_u64(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderPipelineSpecialization {
    pub base: ObjectId,
    pub color_attachments: Vec<Option<ColorAttachmentSpecialization>>,
}

impl RenderPipelineSpecialization {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.base.raw());
        writer.count(self.color_attachments.len())?;
        for attachment in &self.color_attachments {
            match attachment {
                Some(attachment) => {
                    writer.bool(true);
                    attachment.encode(writer);
                }
                None => writer.bool(false),
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let base = ObjectId::from_raw(reader.u32()?);
        let count = reader.count()?;
        let mut color_attachments = Vec::with_capacity(count.min(1 << 10));
        for _ in 0..count {
            color_attachments.push(if reader.bool()? {
                Some(ColorAttachmentSpecialization::decode(reader)?)
            } else {
                None
            });
        }
        Ok(Self {
            base,
            color_attachments,
        })
    }
}

fn apply_attachment_specializations(
    attachments: &mut [Option<ColorAttachmentDesc>],
    specializations: &[Option<ColorAttachmentSpecialization>],
) {
    for (index, override_attachment) in specializations.iter().enumerate() {
        if let Some(override_attachment) = override_attachment
            && let Some(Some(attachment)) = attachments.get_mut(index)
        {
            override_attachment.apply(attachment);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorAttachmentDesc {
    pub pixel_format: u32,
    pub blending_state: u32,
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
        writer.u32(self.blending_state);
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
            blending_state: reader.u32()?,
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

fn encode_color_attachments(
    writer: &mut Writer,
    attachments: &[Option<ColorAttachmentDesc>],
) -> Result<()> {
    writer.count(attachments.len())?;
    for attachment in attachments {
        match attachment {
            Some(desc) => {
                writer.bool(true);
                desc.encode(writer);
            }
            None => writer.bool(false),
        }
    }
    Ok(())
}

fn decode_color_attachments(reader: &mut Reader<'_>) -> Result<Vec<Option<ColorAttachmentDesc>>> {
    let count = reader.count()?;
    let mut attachments = Vec::with_capacity(count.min(1 << 10));
    for _ in 0..count {
        attachments.push(if reader.bool()? {
            Some(ColorAttachmentDesc::decode(reader)?)
        } else {
            None
        });
    }
    Ok(attachments)
}

fn encode_vec3(writer: &mut Writer, values: [u32; 3]) {
    for value in values {
        writer.u32(value);
    }
}

fn decode_vec3(reader: &mut Reader<'_>) -> Result<[u32; 3]> {
    Ok([reader.u32()?, reader.u32()?, reader.u32()?])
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
pub struct TessellationDesc {
    pub patch_type: u32,
    pub patch_control_point_count: Option<u32>,
    pub partition_mode: u32,
    pub max_factor: u32,
    pub factor_scale_enabled: bool,
    pub factor_format: u32,
    pub control_point_index_type: u32,
    pub factor_step_function: u32,
    pub output_winding_order: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VertexPipelineDesc {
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
    pub color_attachment_mapping_state: u32,
    pub tessellation: Option<TessellationDesc>,
}

impl VertexPipelineDesc {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.vertex_function.raw());
        put_option_object(writer, self.fragment_function);
        match &self.vertex_descriptor {
            Some(descriptor) => {
                writer.bool(true);
                descriptor.encode(writer)?;
            }
            None => writer.bool(false),
        }
        encode_color_attachments(writer, &self.color_attachments)?;
        put_option_u32(writer, self.depth_attachment_format);
        put_option_u32(writer, self.stencil_attachment_format);
        writer.u32(self.sample_count);
        writer.bool(self.alpha_to_coverage_enabled);
        writer.bool(self.rasterization_enabled);
        writer.u32(self.input_primitive_topology);
        writer.bool(self.support_indirect_command_buffers);
        writer.u32(self.color_attachment_mapping_state);
        match &self.tessellation {
            Some(tessellation) => {
                writer.bool(true);
                writer.u32(tessellation.patch_type);
                put_option_u32(writer, tessellation.patch_control_point_count);
                writer.u32(tessellation.partition_mode);
                writer.u32(tessellation.max_factor);
                writer.bool(tessellation.factor_scale_enabled);
                writer.u32(tessellation.factor_format);
                writer.u32(tessellation.control_point_index_type);
                writer.u32(tessellation.factor_step_function);
                writer.u32(tessellation.output_winding_order);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let vertex_function = ObjectId::from_raw(reader.u32()?);
        let fragment_function = get_option_object(reader)?;
        let vertex_descriptor = if reader.bool()? {
            Some(VertexDescriptorDesc::decode(reader)?)
        } else {
            None
        };
        let color_attachments = decode_color_attachments(reader)?;
        let depth_attachment_format = get_option_u32(reader)?;
        let stencil_attachment_format = get_option_u32(reader)?;
        let sample_count = reader.u32()?;
        let alpha_to_coverage_enabled = reader.bool()?;
        let rasterization_enabled = reader.bool()?;
        let input_primitive_topology = reader.u32()?;
        let support_indirect_command_buffers = reader.bool()?;
        let color_attachment_mapping_state = reader.u32()?;
        let tessellation = if reader.bool()? {
            Some(TessellationDesc {
                patch_type: reader.u32()?,
                patch_control_point_count: get_option_u32(reader)?,
                partition_mode: reader.u32()?,
                max_factor: reader.u32()?,
                factor_scale_enabled: reader.bool()?,
                factor_format: reader.u32()?,
                control_point_index_type: reader.u32()?,
                factor_step_function: reader.u32()?,
                output_winding_order: reader.u32()?,
            })
        } else {
            None
        };
        Ok(Self {
            vertex_function,
            fragment_function,
            vertex_descriptor,
            color_attachments,
            depth_attachment_format,
            stencil_attachment_format,
            sample_count,
            alpha_to_coverage_enabled,
            rasterization_enabled,
            input_primitive_topology,
            support_indirect_command_buffers,
            color_attachment_mapping_state,
            tessellation,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshPipelineDesc {
    pub object_function: Option<ObjectId>,
    pub mesh_function: Option<ObjectId>,
    pub fragment_function: Option<ObjectId>,
    pub color_attachments: Vec<Option<ColorAttachmentDesc>>,
    pub depth_attachment_format: Option<u32>,
    pub stencil_attachment_format: Option<u32>,
    pub sample_count: u32,
    pub alpha_to_coverage_enabled: bool,
    pub alpha_to_one_enabled: bool,
    pub rasterization_enabled: bool,
    pub support_indirect_command_buffers: bool,
    pub color_attachment_mapping_state: u32,
    pub payload_memory_length: u32,
    pub max_total_threads_per_object_threadgroup: u32,
    pub max_total_threads_per_mesh_threadgroup: u32,
    pub max_total_threadgroups_per_mesh_grid: u32,
    pub object_threadgroup_size_is_multiple_of_thread_execution_width: bool,
    pub mesh_threadgroup_size_is_multiple_of_thread_execution_width: bool,
    pub required_threads_per_object_threadgroup: [u32; 3],
    pub required_threads_per_mesh_threadgroup: [u32; 3],
}

impl MeshPipelineDesc {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_object(writer, self.object_function);
        put_option_object(writer, self.mesh_function);
        put_option_object(writer, self.fragment_function);
        encode_color_attachments(writer, &self.color_attachments)?;
        put_option_u32(writer, self.depth_attachment_format);
        put_option_u32(writer, self.stencil_attachment_format);
        writer.u32(self.sample_count);
        writer.bool(self.alpha_to_coverage_enabled);
        writer.bool(self.alpha_to_one_enabled);
        writer.bool(self.rasterization_enabled);
        writer.bool(self.support_indirect_command_buffers);
        writer.u32(self.color_attachment_mapping_state);
        writer.u32(self.payload_memory_length);
        writer.u32(self.max_total_threads_per_object_threadgroup);
        writer.u32(self.max_total_threads_per_mesh_threadgroup);
        writer.u32(self.max_total_threadgroups_per_mesh_grid);
        writer.bool(self.object_threadgroup_size_is_multiple_of_thread_execution_width);
        writer.bool(self.mesh_threadgroup_size_is_multiple_of_thread_execution_width);
        encode_vec3(writer, self.required_threads_per_object_threadgroup);
        encode_vec3(writer, self.required_threads_per_mesh_threadgroup);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            object_function: get_option_object(reader)?,
            mesh_function: get_option_object(reader)?,
            fragment_function: get_option_object(reader)?,
            color_attachments: decode_color_attachments(reader)?,
            depth_attachment_format: get_option_u32(reader)?,
            stencil_attachment_format: get_option_u32(reader)?,
            sample_count: reader.u32()?,
            alpha_to_coverage_enabled: reader.bool()?,
            alpha_to_one_enabled: reader.bool()?,
            rasterization_enabled: reader.bool()?,
            support_indirect_command_buffers: reader.bool()?,
            color_attachment_mapping_state: reader.u32()?,
            payload_memory_length: reader.u32()?,
            max_total_threads_per_object_threadgroup: reader.u32()?,
            max_total_threads_per_mesh_threadgroup: reader.u32()?,
            max_total_threadgroups_per_mesh_grid: reader.u32()?,
            object_threadgroup_size_is_multiple_of_thread_execution_width: reader.bool()?,
            mesh_threadgroup_size_is_multiple_of_thread_execution_width: reader.bool()?,
            required_threads_per_object_threadgroup: decode_vec3(reader)?,
            required_threads_per_mesh_threadgroup: decode_vec3(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TilePipelineDesc {
    pub tile_function: ObjectId,
    pub color_attachments: Vec<Option<u32>>,
    pub sample_count: u32,
    pub threadgroup_size_matches_tile_size: bool,
    pub max_total_threads_per_threadgroup: u32,
    pub required_threads_per_threadgroup: [u32; 3],
}

impl TilePipelineDesc {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.tile_function.raw());
        writer.count(self.color_attachments.len())?;
        for format in &self.color_attachments {
            writer.bool(format.is_some());
            if let Some(format) = format {
                writer.u32(*format);
            }
        }
        writer.u32(self.sample_count);
        writer.bool(self.threadgroup_size_matches_tile_size);
        writer.u32(self.max_total_threads_per_threadgroup);
        encode_vec3(writer, self.required_threads_per_threadgroup);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tile_function = ObjectId::from_raw(reader.u32()?);
        let count = reader.count()?;
        let mut color_attachments = Vec::with_capacity(count.min(1 << 10));
        for _ in 0..count {
            color_attachments.push(if reader.bool()? {
                Some(reader.u32()?)
            } else {
                None
            });
        }
        Ok(Self {
            tile_function,
            color_attachments,
            sample_count: reader.u32()?,
            threadgroup_size_matches_tile_size: reader.bool()?,
            max_total_threads_per_threadgroup: reader.u32()?,
            required_threads_per_threadgroup: decode_vec3(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderPipelineDesc {
    Vertex(VertexPipelineDesc),
    Mesh(MeshPipelineDesc),
    Tile(TilePipelineDesc),
}

impl RenderPipelineDesc {
    pub fn apply_specialization(&mut self, specialization: &RenderPipelineSpecialization) {
        match self {
            Self::Vertex(pipeline) => apply_attachment_specializations(
                &mut pipeline.color_attachments,
                &specialization.color_attachments,
            ),
            Self::Mesh(pipeline) => apply_attachment_specializations(
                &mut pipeline.color_attachments,
                &specialization.color_attachments,
            ),
            Self::Tile(pipeline) => {
                for (index, override_attachment) in
                    specialization.color_attachments.iter().enumerate()
                {
                    if let Some(format) = override_attachment
                        .as_ref()
                        .and_then(|attachment| attachment.pixel_format)
                        && let Some(slot) = pipeline.color_attachments.get_mut(index)
                    {
                        *slot = Some(format);
                    }
                }
            }
        }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Vertex(desc) => {
                writer.u8(0);
                desc.encode(writer)
            }
            Self::Mesh(desc) => {
                writer.u8(1);
                desc.encode(writer)
            }
            Self::Tile(desc) => {
                writer.u8(2);
                desc.encode(writer)
            }
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Vertex(VertexPipelineDesc::decode(reader)?)),
            1 => Ok(Self::Mesh(MeshPipelineDesc::decode(reader)?)),
            2 => Ok(Self::Tile(TilePipelineDesc::decode(reader)?)),
            value => Err(unknown_tag("metal render pipeline", value)),
        }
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageLinkingDesc {
    pub max_call_stack_depth: u64,
    pub binary_functions: Vec<ObjectId>,
    pub preloaded_libraries: Vec<ObjectId>,
}

impl StageLinkingDesc {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.max_call_stack_depth);
        encode_objects(writer, &self.binary_functions)?;
        encode_objects(writer, &self.preloaded_libraries)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let max_call_stack_depth = reader.u64()?;
        let binary_functions = decode_objects(reader)?;
        let preloaded_libraries = decode_objects(reader)?;
        Ok(Self {
            max_call_stack_depth,
            binary_functions,
            preloaded_libraries,
        })
    }
}

fn encode_option_stage(writer: &mut Writer, stage: &Option<Box<StageLinkingDesc>>) -> Result<()> {
    match stage {
        Some(stage) => {
            writer.bool(true);
            stage.encode(writer)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn decode_option_stage(reader: &mut Reader<'_>) -> Result<Option<Box<StageLinkingDesc>>> {
    Ok(if reader.bool()? {
        Some(Box::new(StageLinkingDesc::decode(reader)?))
    } else {
        None
    })
}

fn encode_objects(writer: &mut Writer, objects: &[ObjectId]) -> Result<()> {
    writer.count(objects.len())?;
    for object in objects {
        writer.u32(object.raw());
    }
    Ok(())
}

fn decode_objects(reader: &mut Reader<'_>) -> Result<Vec<ObjectId>> {
    let count = reader.count()?;
    let mut objects = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        objects.push(ObjectId::from_raw(reader.u32()?));
    }
    Ok(objects)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionGroup {
    pub name: String,
    pub functions: Vec<ObjectId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkedFunctionSet {
    pub functions: Vec<ObjectId>,
    pub binary_functions: Vec<ObjectId>,
    pub private_functions: Vec<ObjectId>,
    pub groups: Vec<FunctionGroup>,
}

impl LinkedFunctionSet {
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty()
            && self.binary_functions.is_empty()
            && self.private_functions.is_empty()
            && self.groups.is_empty()
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        encode_objects(writer, &self.functions)?;
        encode_objects(writer, &self.binary_functions)?;
        encode_objects(writer, &self.private_functions)?;
        writer.count(self.groups.len())?;
        for group in &self.groups {
            writer.string(&group.name)?;
            encode_objects(writer, &group.functions)?;
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let functions = decode_objects(reader)?;
        let binary_functions = decode_objects(reader)?;
        let private_functions = decode_objects(reader)?;
        let count = reader.count()?;
        let mut groups = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            groups.push(FunctionGroup {
                name: reader.string()?,
                functions: decode_objects(reader)?,
            });
        }
        Ok(Self {
            functions,
            binary_functions,
            private_functions,
            groups,
        })
    }
}

fn encode_option_linked(writer: &mut Writer, value: &Option<Box<LinkedFunctionSet>>) -> Result<()> {
    match value {
        Some(set) => {
            writer.bool(true);
            set.encode(writer)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn decode_option_linked(reader: &mut Reader<'_>) -> Result<Option<Box<LinkedFunctionSet>>> {
    Ok(if reader.bool()? {
        Some(Box::new(LinkedFunctionSet::decode(reader)?))
    } else {
        None
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageStaticLinking {
    pub function_descriptors: Vec<ObjectId>,
    pub private_function_descriptors: Vec<ObjectId>,
    pub groups: Vec<FunctionGroup>,
}

impl StageStaticLinking {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        encode_objects(writer, &self.function_descriptors)?;
        encode_objects(writer, &self.private_function_descriptors)?;
        writer.count(self.groups.len())?;
        for group in &self.groups {
            writer.string(&group.name)?;
            encode_objects(writer, &group.functions)?;
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let function_descriptors = decode_objects(reader)?;
        let private_function_descriptors = decode_objects(reader)?;
        let count = reader.count()?;
        let mut groups = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            groups.push(FunctionGroup {
                name: reader.string()?,
                functions: decode_objects(reader)?,
            });
        }
        Ok(Self {
            function_descriptors,
            private_function_descriptors,
            groups,
        })
    }
}

fn encode_option_static(
    writer: &mut Writer,
    stage: &Option<Box<StageStaticLinking>>,
) -> Result<()> {
    match stage {
        Some(stage) => {
            writer.bool(true);
            stage.encode(writer)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn decode_option_static(reader: &mut Reader<'_>) -> Result<Option<Box<StageStaticLinking>>> {
    Ok(if reader.bool()? {
        Some(Box::new(StageStaticLinking::decode(reader)?))
    } else {
        None
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderBinaryAdditions {
    pub vertex: Vec<ObjectId>,
    pub fragment: Vec<ObjectId>,
    pub tile: Vec<ObjectId>,
    pub object: Vec<ObjectId>,
    pub mesh: Vec<ObjectId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PipelineLinkingDesc {
    DynamicRender {
        vertex: Option<Box<StageLinkingDesc>>,
        fragment: Option<Box<StageLinkingDesc>>,
        tile: Option<Box<StageLinkingDesc>>,
        object: Option<Box<StageLinkingDesc>>,
        mesh: Option<Box<StageLinkingDesc>>,
        vertex_static: Option<Box<StageStaticLinking>>,
        fragment_static: Option<Box<StageStaticLinking>>,
        tile_static: Option<Box<StageStaticLinking>>,
        object_static: Option<Box<StageStaticLinking>>,
        mesh_static: Option<Box<StageStaticLinking>>,
        support_vertex_binary_linking: bool,
        support_fragment_binary_linking: bool,
        support_object_binary_linking: bool,
        support_mesh_binary_linking: bool,
        support_binary_linking: bool,
    },
    DynamicCompute {
        stage: Option<Box<StageLinkingDesc>>,
        static_linking: Option<Box<StageStaticLinking>>,
        support_binary_linking: bool,
        thread_group_size_is_multiple_of_thread_execution_width: bool,
        max_total_threads_per_threadgroup: u32,
        required_threads_per_threadgroup: [u32; 3],
        support_indirect_command_buffers: bool,
    },
    DerivedRender {
        base: ObjectId,
        vertex: Vec<ObjectId>,
        fragment: Vec<ObjectId>,
        tile: Vec<ObjectId>,
        object: Vec<ObjectId>,
        mesh: Vec<ObjectId>,
    },
    DerivedCompute {
        base: ObjectId,
        binary_functions: Vec<ObjectId>,
    },
    LinkedRender {
        vertex: Option<Box<LinkedFunctionSet>>,
        fragment: Option<Box<LinkedFunctionSet>>,
        tile: Option<Box<LinkedFunctionSet>>,
        object: Option<Box<LinkedFunctionSet>>,
        mesh: Option<Box<LinkedFunctionSet>>,
        support_adding_vertex_binary_functions: bool,
        support_adding_fragment_binary_functions: bool,
        support_adding_binary_functions: bool,
        max_call_stack_depth: u64,
        preloaded_libraries: Vec<ObjectId>,
    },
    LinkedCompute {
        thread_group_size_is_multiple_of_thread_execution_width: bool,
        max_total_threads_per_threadgroup: u32,
        required_threads_per_threadgroup: [u32; 3],
        support_indirect_command_buffers: bool,
        support_adding_binary_functions: bool,
        max_call_stack_depth: u64,
        linked: Option<Box<LinkedFunctionSet>>,
        preloaded_libraries: Vec<ObjectId>,
    },
    BinaryCompute {
        base: ObjectId,
        functions: Vec<ObjectId>,
    },
    BinaryRender {
        base: ObjectId,
        vertex: Vec<ObjectId>,
        fragment: Vec<ObjectId>,
        tile: Vec<ObjectId>,
    },
}

impl PipelineLinkingDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::DynamicRender {
                vertex,
                fragment,
                tile,
                object,
                mesh,
                vertex_static,
                fragment_static,
                tile_static,
                object_static,
                mesh_static,
                support_vertex_binary_linking,
                support_fragment_binary_linking,
                support_object_binary_linking,
                support_mesh_binary_linking,
                support_binary_linking,
            } => {
                writer.u8(0);
                encode_option_stage(writer, vertex)?;
                encode_option_stage(writer, fragment)?;
                encode_option_stage(writer, tile)?;
                encode_option_stage(writer, object)?;
                encode_option_stage(writer, mesh)?;
                encode_option_static(writer, vertex_static)?;
                encode_option_static(writer, fragment_static)?;
                encode_option_static(writer, tile_static)?;
                encode_option_static(writer, object_static)?;
                encode_option_static(writer, mesh_static)?;
                writer.bool(*support_vertex_binary_linking);
                writer.bool(*support_fragment_binary_linking);
                writer.bool(*support_object_binary_linking);
                writer.bool(*support_mesh_binary_linking);
                writer.bool(*support_binary_linking);
            }
            Self::DynamicCompute {
                stage,
                static_linking,
                support_binary_linking,
                thread_group_size_is_multiple_of_thread_execution_width,
                max_total_threads_per_threadgroup,
                required_threads_per_threadgroup,
                support_indirect_command_buffers,
            } => {
                writer.u8(1);
                encode_option_stage(writer, stage)?;
                encode_option_static(writer, static_linking)?;
                writer.bool(*support_binary_linking);
                writer.bool(*thread_group_size_is_multiple_of_thread_execution_width);
                writer.u32(*max_total_threads_per_threadgroup);
                encode_vec3(writer, *required_threads_per_threadgroup);
                writer.bool(*support_indirect_command_buffers);
            }
            Self::DerivedRender {
                base,
                vertex,
                fragment,
                tile,
                object,
                mesh,
            } => {
                writer.u8(2);
                writer.u32(base.raw());
                encode_objects(writer, vertex)?;
                encode_objects(writer, fragment)?;
                encode_objects(writer, tile)?;
                encode_objects(writer, object)?;
                encode_objects(writer, mesh)?;
            }
            Self::DerivedCompute {
                base,
                binary_functions,
            } => {
                writer.u8(3);
                writer.u32(base.raw());
                encode_objects(writer, binary_functions)?;
            }
            Self::LinkedRender {
                vertex,
                fragment,
                tile,
                object,
                mesh,
                support_adding_vertex_binary_functions,
                support_adding_fragment_binary_functions,
                support_adding_binary_functions,
                max_call_stack_depth,
                preloaded_libraries,
            } => {
                writer.u8(4);
                encode_option_linked(writer, vertex)?;
                encode_option_linked(writer, fragment)?;
                encode_option_linked(writer, tile)?;
                encode_option_linked(writer, object)?;
                encode_option_linked(writer, mesh)?;
                writer.bool(*support_adding_vertex_binary_functions);
                writer.bool(*support_adding_fragment_binary_functions);
                writer.bool(*support_adding_binary_functions);
                writer.u64(*max_call_stack_depth);
                encode_objects(writer, preloaded_libraries)?;
            }
            Self::LinkedCompute {
                thread_group_size_is_multiple_of_thread_execution_width,
                max_total_threads_per_threadgroup,
                required_threads_per_threadgroup,
                support_indirect_command_buffers,
                support_adding_binary_functions,
                max_call_stack_depth,
                linked,
                preloaded_libraries,
            } => {
                writer.u8(5);
                writer.bool(*thread_group_size_is_multiple_of_thread_execution_width);
                writer.u32(*max_total_threads_per_threadgroup);
                encode_vec3(writer, *required_threads_per_threadgroup);
                writer.bool(*support_indirect_command_buffers);
                writer.bool(*support_adding_binary_functions);
                writer.u64(*max_call_stack_depth);
                encode_option_linked(writer, linked)?;
                encode_objects(writer, preloaded_libraries)?;
            }
            Self::BinaryCompute { base, functions } => {
                writer.u8(6);
                writer.u32(base.raw());
                encode_objects(writer, functions)?;
            }
            Self::BinaryRender {
                base,
                vertex,
                fragment,
                tile,
            } => {
                writer.u8(7);
                writer.u32(base.raw());
                encode_objects(writer, vertex)?;
                encode_objects(writer, fragment)?;
                encode_objects(writer, tile)?;
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::DynamicRender {
                vertex: decode_option_stage(reader)?,
                fragment: decode_option_stage(reader)?,
                tile: decode_option_stage(reader)?,
                object: decode_option_stage(reader)?,
                mesh: decode_option_stage(reader)?,
                vertex_static: decode_option_static(reader)?,
                fragment_static: decode_option_static(reader)?,
                tile_static: decode_option_static(reader)?,
                object_static: decode_option_static(reader)?,
                mesh_static: decode_option_static(reader)?,
                support_vertex_binary_linking: reader.bool()?,
                support_fragment_binary_linking: reader.bool()?,
                support_object_binary_linking: reader.bool()?,
                support_mesh_binary_linking: reader.bool()?,
                support_binary_linking: reader.bool()?,
            }),
            1 => Ok(Self::DynamicCompute {
                stage: decode_option_stage(reader)?,
                static_linking: decode_option_static(reader)?,
                support_binary_linking: reader.bool()?,
                thread_group_size_is_multiple_of_thread_execution_width: reader.bool()?,
                max_total_threads_per_threadgroup: reader.u32()?,
                required_threads_per_threadgroup: decode_vec3(reader)?,
                support_indirect_command_buffers: reader.bool()?,
            }),
            2 => Ok(Self::DerivedRender {
                base: ObjectId::from_raw(reader.u32()?),
                vertex: decode_objects(reader)?,
                fragment: decode_objects(reader)?,
                tile: decode_objects(reader)?,
                object: decode_objects(reader)?,
                mesh: decode_objects(reader)?,
            }),
            3 => Ok(Self::DerivedCompute {
                base: ObjectId::from_raw(reader.u32()?),
                binary_functions: decode_objects(reader)?,
            }),
            4 => Ok(Self::LinkedRender {
                vertex: decode_option_linked(reader)?,
                fragment: decode_option_linked(reader)?,
                tile: decode_option_linked(reader)?,
                object: decode_option_linked(reader)?,
                mesh: decode_option_linked(reader)?,
                support_adding_vertex_binary_functions: reader.bool()?,
                support_adding_fragment_binary_functions: reader.bool()?,
                support_adding_binary_functions: reader.bool()?,
                max_call_stack_depth: reader.u64()?,
                preloaded_libraries: decode_objects(reader)?,
            }),
            5 => Ok(Self::LinkedCompute {
                thread_group_size_is_multiple_of_thread_execution_width: reader.bool()?,
                max_total_threads_per_threadgroup: reader.u32()?,
                required_threads_per_threadgroup: decode_vec3(reader)?,
                support_indirect_command_buffers: reader.bool()?,
                support_adding_binary_functions: reader.bool()?,
                max_call_stack_depth: reader.u64()?,
                linked: decode_option_linked(reader)?,
                preloaded_libraries: decode_objects(reader)?,
            }),
            6 => Ok(Self::BinaryCompute {
                base: ObjectId::from_raw(reader.u32()?),
                functions: decode_objects(reader)?,
            }),
            7 => Ok(Self::BinaryRender {
                base: ObjectId::from_raw(reader.u32()?),
                vertex: decode_objects(reader)?,
                fragment: decode_objects(reader)?,
                tile: decode_objects(reader)?,
            }),
            value => Err(unknown_tag("metal pipeline linking", value)),
        }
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
