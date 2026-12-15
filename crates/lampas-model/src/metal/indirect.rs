use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

use super::command::{DrawArguments, DrawIndexedArguments};
use super::pipeline::{decode_option_object, encode_option_object, unknown_tag};

#[derive(Clone, Debug, PartialEq)]
pub enum IndirectRenderCommand {
    SetRenderPipelineState(Option<ObjectId>),
    SetVertexBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetFragmentBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetObjectBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetMeshBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetObjectThreadgroupMemoryLength {
        length: u64,
        index: u32,
    },
    DrawPrimitives(DrawArguments),
    DrawIndexedPrimitives(DrawIndexedArguments),
    SetBarrier,
    ClearBarrier,
    SetDepthStencilState(Option<ObjectId>),
    SetDepthBias {
        depth_bias: f32,
        slope_scale: f32,
        clamp: f32,
    },
    SetDepthClipMode(u32),
    SetCullMode(u32),
    SetFrontFacingWinding(u32),
    SetTriangleFillMode(u32),
    Reset,
}

impl IndirectRenderCommand {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::SetRenderPipelineState(pipeline) => {
                writer.u8(0);
                encode_option_object(writer, *pipeline);
            }
            Self::SetVertexBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(1);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetFragmentBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(2);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetObjectBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(3);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetMeshBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(4);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetObjectThreadgroupMemoryLength { length, index } => {
                writer.u8(5);
                writer.u64(*length);
                writer.u32(*index);
            }
            Self::DrawPrimitives(draw) => {
                writer.u8(6);
                writer.u32(draw.primitive_type);
                writer.u32(draw.vertex_start);
                writer.u32(draw.vertex_count);
                writer.u32(draw.instance_count);
                writer.u32(draw.base_instance);
            }
            Self::DrawIndexedPrimitives(draw) => {
                writer.u8(7);
                writer.u32(draw.primitive_type);
                writer.u32(draw.index_count);
                writer.u32(draw.index_type);
                encode_option_object(writer, draw.index_buffer);
                writer.u64(draw.index_buffer_offset);
                writer.u32(draw.instance_count);
                writer.i32(draw.base_vertex);
                writer.u32(draw.base_instance);
            }
            Self::SetBarrier => writer.u8(8),
            Self::ClearBarrier => writer.u8(9),
            Self::SetDepthStencilState(state) => {
                writer.u8(10);
                encode_option_object(writer, *state);
            }
            Self::SetDepthBias {
                depth_bias,
                slope_scale,
                clamp,
            } => {
                writer.u8(11);
                writer.f32(*depth_bias);
                writer.f32(*slope_scale);
                writer.f32(*clamp);
            }
            Self::SetDepthClipMode(mode) => {
                writer.u8(12);
                writer.u32(*mode);
            }
            Self::SetCullMode(mode) => {
                writer.u8(13);
                writer.u32(*mode);
            }
            Self::SetFrontFacingWinding(winding) => {
                writer.u8(14);
                writer.u32(*winding);
            }
            Self::SetTriangleFillMode(mode) => {
                writer.u8(15);
                writer.u32(*mode);
            }
            Self::Reset => writer.u8(16),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        let command = match tag {
            0 => Self::SetRenderPipelineState(decode_option_object(reader)?),
            1 => Self::SetVertexBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            2 => Self::SetFragmentBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            3 => Self::SetObjectBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            4 => Self::SetMeshBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            5 => Self::SetObjectThreadgroupMemoryLength {
                length: reader.u64()?,
                index: reader.u32()?,
            },
            6 => Self::DrawPrimitives(DrawArguments {
                primitive_type: reader.u32()?,
                vertex_start: reader.u32()?,
                vertex_count: reader.u32()?,
                instance_count: reader.u32()?,
                base_instance: reader.u32()?,
            }),
            7 => Self::DrawIndexedPrimitives(DrawIndexedArguments {
                primitive_type: reader.u32()?,
                index_count: reader.u32()?,
                index_type: reader.u32()?,
                index_buffer: decode_option_object(reader)?,
                index_buffer_offset: reader.u64()?,
                instance_count: reader.u32()?,
                base_vertex: reader.i32()?,
                base_instance: reader.u32()?,
            }),
            8 => Self::SetBarrier,
            9 => Self::ClearBarrier,
            10 => Self::SetDepthStencilState(decode_option_object(reader)?),
            11 => Self::SetDepthBias {
                depth_bias: reader.f32()?,
                slope_scale: reader.f32()?,
                clamp: reader.f32()?,
            },
            12 => Self::SetDepthClipMode(reader.u32()?),
            13 => Self::SetCullMode(reader.u32()?),
            14 => Self::SetFrontFacingWinding(reader.u32()?),
            15 => Self::SetTriangleFillMode(reader.u32()?),
            16 => Self::Reset,
            value => return Err(unknown_tag("metal indirect render command", value)),
        };
        Ok(command)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum IndirectComputeCommand {
    SetComputePipelineState(Option<ObjectId>),
    SetKernelBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetThreadgroupMemoryLength {
        length: u64,
        index: u32,
    },
    DispatchThreadgroups {
        groups: [u32; 3],
        threads_per_threadgroup: [u32; 3],
    },
    DispatchThreads {
        threads: [u32; 3],
        threads_per_threadgroup: [u32; 3],
    },
    SetBarrier,
    ClearBarrier,
    SetImageblockWidthHeight {
        width: u32,
        height: u32,
    },
    Reset,
}

impl IndirectComputeCommand {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::SetComputePipelineState(pipeline) => {
                writer.u8(0);
                encode_option_object(writer, *pipeline);
            }
            Self::SetKernelBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(1);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetThreadgroupMemoryLength { length, index } => {
                writer.u8(2);
                writer.u64(*length);
                writer.u32(*index);
            }
            Self::DispatchThreadgroups {
                groups,
                threads_per_threadgroup,
            } => {
                writer.u8(3);
                for value in groups {
                    writer.u32(*value);
                }
                for value in threads_per_threadgroup {
                    writer.u32(*value);
                }
            }
            Self::DispatchThreads {
                threads,
                threads_per_threadgroup,
            } => {
                writer.u8(4);
                for value in threads {
                    writer.u32(*value);
                }
                for value in threads_per_threadgroup {
                    writer.u32(*value);
                }
            }
            Self::SetBarrier => writer.u8(5),
            Self::ClearBarrier => writer.u8(6),
            Self::SetImageblockWidthHeight { width, height } => {
                writer.u8(7);
                writer.u32(*width);
                writer.u32(*height);
            }
            Self::Reset => writer.u8(8),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        let command = match tag {
            0 => Self::SetComputePipelineState(decode_option_object(reader)?),
            1 => Self::SetKernelBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            2 => Self::SetThreadgroupMemoryLength {
                length: reader.u64()?,
                index: reader.u32()?,
            },
            3 => Self::DispatchThreadgroups {
                groups: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_threadgroup: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            4 => Self::DispatchThreads {
                threads: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_threadgroup: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            5 => Self::SetBarrier,
            6 => Self::ClearBarrier,
            7 => Self::SetImageblockWidthHeight {
                width: reader.u32()?,
                height: reader.u32()?,
            },
            8 => Self::Reset,
            value => return Err(unknown_tag("metal indirect compute command", value)),
        };
        Ok(command)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum IndirectCommand {
    Render(IndirectRenderCommand),
    Compute(IndirectComputeCommand),
}

impl IndirectCommand {
    pub fn is_compute(&self) -> bool {
        matches!(self, Self::Compute(_))
    }

    pub fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Render(command) => {
                writer.u8(0);
                command.encode(writer);
            }
            Self::Compute(command) => {
                writer.u8(1);
                command.encode(writer);
            }
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Render(IndirectRenderCommand::decode(reader)?)),
            1 => Ok(Self::Compute(IndirectComputeCommand::decode(reader)?)),
            value => Err(Error::UnknownTag {
                kind: "metal indirect command",
                value: u32::from(value),
            }),
        }
    }
}

pub fn encode_slots(writer: &mut Writer, slots: &[Vec<IndirectCommand>]) -> Result<()> {
    writer.count(slots.len())?;
    for commands in slots {
        writer.count(commands.len())?;
        for command in commands {
            command.encode(writer);
        }
    }
    Ok(())
}

pub fn decode_slots(reader: &mut Reader<'_>) -> Result<Vec<Vec<IndirectCommand>>> {
    let count = reader.count()?;
    let mut slots = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        let commands = reader.count()?;
        let mut list = Vec::with_capacity(commands.min(1 << 10));
        for _ in 0..commands {
            list.push(IndirectCommand::decode(reader)?);
        }
        slots.push(list);
    }
    Ok(slots)
}
