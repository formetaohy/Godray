use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

use super::acceleration::AccelerationStructureDesc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferDesc {
    pub length: u64,
    pub options: u64,
}

impl BufferDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.length);
        writer.u64(self.options);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            length: reader.u64()?,
            options: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDesc {
    pub texture_type: u32,
    pub pixel_format: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mipmap_level_count: u32,
    pub sample_count: u32,
    pub array_length: u32,
    pub usage: u64,
    pub options: u64,
}

impl TextureDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.texture_type);
        writer.u32(self.pixel_format);
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.depth);
        writer.u32(self.mipmap_level_count);
        writer.u32(self.sample_count);
        writer.u32(self.array_length);
        writer.u64(self.usage);
        writer.u64(self.options);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            texture_type: reader.u32()?,
            pixel_format: reader.u32()?,
            width: reader.u32()?,
            height: reader.u32()?,
            depth: reader.u32()?,
            mipmap_level_count: reader.u32()?,
            sample_count: reader.u32()?,
            array_length: reader.u32()?,
            usage: reader.u64()?,
            options: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndirectCommandBufferDesc {
    pub command_types: u64,
    pub inherit_pipeline_state: bool,
    pub inherit_buffers: bool,
    pub inherit_depth_stencil_state: bool,
    pub inherit_depth_bias: bool,
    pub inherit_depth_clip_mode: bool,
    pub inherit_cull_mode: bool,
    pub inherit_front_facing_winding: bool,
    pub inherit_triangle_fill_mode: bool,
    pub max_command_count: u32,
    pub max_vertex_buffer_bind_count: u32,
    pub max_fragment_buffer_bind_count: u32,
    pub max_kernel_buffer_bind_count: u32,
    pub max_kernel_threadgroup_memory_bind_count: u32,
    pub max_object_buffer_bind_count: u32,
    pub max_mesh_buffer_bind_count: u32,
    pub max_object_threadgroup_memory_bind_count: u32,
    pub support_ray_tracing: bool,
    pub support_dynamic_attribute_stride: bool,
    pub support_color_attachment_mapping: bool,
    pub options: u64,
}

pub const INDIRECT_COMMAND_CONCURRENT_DISPATCH: u64 = 16;
pub const INDIRECT_COMMAND_CONCURRENT_DISPATCH_THREADS: u64 = 32;

impl IndirectCommandBufferDesc {
    pub const fn compute(&self) -> bool {
        self.command_types
            & (INDIRECT_COMMAND_CONCURRENT_DISPATCH | INDIRECT_COMMAND_CONCURRENT_DISPATCH_THREADS)
            != 0
    }

    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.command_types);
        writer.bool(self.inherit_pipeline_state);
        writer.bool(self.inherit_buffers);
        writer.bool(self.inherit_depth_stencil_state);
        writer.bool(self.inherit_depth_bias);
        writer.bool(self.inherit_depth_clip_mode);
        writer.bool(self.inherit_cull_mode);
        writer.bool(self.inherit_front_facing_winding);
        writer.bool(self.inherit_triangle_fill_mode);
        writer.u32(self.max_command_count);
        writer.u32(self.max_vertex_buffer_bind_count);
        writer.u32(self.max_fragment_buffer_bind_count);
        writer.u32(self.max_kernel_buffer_bind_count);
        writer.u32(self.max_kernel_threadgroup_memory_bind_count);
        writer.u32(self.max_object_buffer_bind_count);
        writer.u32(self.max_mesh_buffer_bind_count);
        writer.u32(self.max_object_threadgroup_memory_bind_count);
        writer.bool(self.support_ray_tracing);
        writer.bool(self.support_dynamic_attribute_stride);
        writer.bool(self.support_color_attachment_mapping);
        writer.u64(self.options);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            command_types: reader.u64()?,
            inherit_pipeline_state: reader.bool()?,
            inherit_buffers: reader.bool()?,
            inherit_depth_stencil_state: reader.bool()?,
            inherit_depth_bias: reader.bool()?,
            inherit_depth_clip_mode: reader.bool()?,
            inherit_cull_mode: reader.bool()?,
            inherit_front_facing_winding: reader.bool()?,
            inherit_triangle_fill_mode: reader.bool()?,
            max_command_count: reader.u32()?,
            max_vertex_buffer_bind_count: reader.u32()?,
            max_fragment_buffer_bind_count: reader.u32()?,
            max_kernel_buffer_bind_count: reader.u32()?,
            max_kernel_threadgroup_memory_bind_count: reader.u32()?,
            max_object_buffer_bind_count: reader.u32()?,
            max_mesh_buffer_bind_count: reader.u32()?,
            max_object_threadgroup_memory_bind_count: reader.u32()?,
            support_ray_tracing: reader.bool()?,
            support_dynamic_attribute_stride: reader.bool()?,
            support_color_attachment_mapping: reader.bool()?,
            options: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArgumentTableDesc {
    pub max_buffer_bind_count: u32,
    pub max_texture_bind_count: u32,
    pub max_sampler_state_bind_count: u32,
    pub initialize_bindings: bool,
    pub support_attribute_strides: bool,
}

impl ArgumentTableDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.max_buffer_bind_count);
        writer.u32(self.max_texture_bind_count);
        writer.u32(self.max_sampler_state_bind_count);
        writer.bool(self.initialize_bindings);
        writer.bool(self.support_attribute_strides);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            max_buffer_bind_count: reader.u32()?,
            max_texture_bind_count: reader.u32()?,
            max_sampler_state_bind_count: reader.u32()?,
            initialize_bindings: reader.bool()?,
            support_attribute_strides: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Buffer(BufferDesc),
    Texture(TextureDesc),
    IndirectCommandBuffer(IndirectCommandBufferDesc),
    AccelerationStructure(AccelerationStructureDesc),
}

impl ResourceKind {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Buffer(_) => "buffer",
            Self::Texture(_) => "texture",
            Self::IndirectCommandBuffer(_) => "indirect command buffer",
            Self::AccelerationStructure(_) => "acceleration structure",
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Buffer(desc) => {
                writer.u8(0);
                desc.encode(writer);
            }
            Self::Texture(desc) => {
                writer.u8(1);
                desc.encode(writer);
            }
            Self::IndirectCommandBuffer(desc) => {
                writer.u8(2);
                desc.encode(writer);
            }
            Self::AccelerationStructure(desc) => {
                writer.u8(3);
                desc.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Buffer(BufferDesc::decode(reader)?)),
            1 => Ok(Self::Texture(TextureDesc::decode(reader)?)),
            2 => Ok(Self::IndirectCommandBuffer(
                IndirectCommandBufferDesc::decode(reader)?,
            )),
            3 => Ok(Self::AccelerationStructure(
                AccelerationStructureDesc::decode(reader)?,
            )),
            value => Err(Error::UnknownTag {
                kind: "metal resource kind",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDesc {
    pub name: String,
    pub kind: ResourceKind,
}

impl ResourceDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        self.kind.encode(writer)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            kind: ResourceKind::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    pub source: bool,
    pub data: Vec<u8>,
}

impl Library {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.bool(self.source);
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            source: reader.bool()?,
            data: reader.bytes()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub library: ObjectId,
    pub name: String,
}

impl Function {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.library.raw());
        writer.string(&self.name)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            library: ObjectId::from_raw(reader.u32()?),
            name: reader.string()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryFunction {
    pub name: String,
    pub function: ObjectId,
    pub options: u64,
}

impl BinaryFunction {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.function.raw());
        writer.u64(self.options);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            function: ObjectId::from_raw(reader.u32()?),
            options: reader.u64()?,
        })
    }
}
