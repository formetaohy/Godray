use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_vec, put_vec};
use crate::error::Result;

use super::pipeline::unknown_tag;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgumentBufferBinding {
    Cleared,
    Resource {
        resource: ObjectId,
    },
    Address {
        buffer: ObjectId,
        offset: u64,
        attribute_stride: Option<u64>,
    },
}

impl ArgumentBufferBinding {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Cleared => writer.u8(0),
            Self::Resource { resource } => {
                writer.u8(1);
                writer.u32(resource.raw());
            }
            Self::Address {
                buffer,
                offset,
                attribute_stride,
            } => {
                writer.u8(2);
                writer.u32(buffer.raw());
                writer.u64(*offset);
                match attribute_stride {
                    Some(stride) => {
                        writer.bool(true);
                        writer.u64(*stride);
                    }
                    None => writer.bool(false),
                }
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Cleared),
            1 => Ok(Self::Resource {
                resource: ObjectId::from_raw(reader.u32()?),
            }),
            2 => Ok(Self::Address {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                attribute_stride: if reader.bool()? {
                    Some(reader.u64()?)
                } else {
                    None
                },
            }),
            value => Err(unknown_tag("metal argument buffer binding", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ArgumentTableState {
    pub buffers: Vec<(u32, ArgumentBufferBinding)>,
    pub textures: Vec<(u32, Option<ObjectId>)>,
    pub samplers: Vec<(u32, Option<ObjectId>)>,
}

impl ArgumentTableState {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.buffers.len())?;
        for (index, binding) in &self.buffers {
            writer.u32(*index);
            binding.encode(writer);
        }
        writer.count(self.textures.len())?;
        for (index, texture) in &self.textures {
            writer.u32(*index);
            match texture {
                Some(id) => {
                    writer.bool(true);
                    writer.u32(id.raw());
                }
                None => writer.bool(false),
            }
        }
        writer.count(self.samplers.len())?;
        for (index, sampler) in &self.samplers {
            writer.u32(*index);
            match sampler {
                Some(id) => {
                    writer.bool(true);
                    writer.u32(id.raw());
                }
                None => writer.bool(false),
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let buffer_count = reader.count()?;
        let mut buffers = Vec::with_capacity(buffer_count.min(64));
        for _ in 0..buffer_count {
            buffers.push((reader.u32()?, ArgumentBufferBinding::decode(reader)?));
        }
        let texture_count = reader.count()?;
        let mut textures = Vec::with_capacity(texture_count.min(64));
        for _ in 0..texture_count {
            let index = reader.u32()?;
            let texture = if reader.bool()? {
                Some(ObjectId::from_raw(reader.u32()?))
            } else {
                None
            };
            textures.push((index, texture));
        }
        let sampler_count = reader.count()?;
        let mut samplers = Vec::with_capacity(sampler_count.min(64));
        for _ in 0..sampler_count {
            let index = reader.u32()?;
            let sampler = if reader.bool()? {
                Some(ObjectId::from_raw(reader.u32()?))
            } else {
                None
            };
            samplers.push((index, sampler));
        }
        Ok(Self {
            buffers,
            textures,
            samplers,
        })
    }
}

pub fn encode_argument_tables(
    writer: &mut Writer,
    tables: &[(ObjectId, super::resource::ArgumentTableDesc)],
) -> Result<()> {
    put_vec(writer, tables, |writer, (id, desc)| {
        writer.u32(id.raw());
        desc.encode(writer);
        Ok(())
    })
}

pub fn decode_argument_tables(
    reader: &mut Reader<'_>,
) -> Result<Vec<(ObjectId, super::resource::ArgumentTableDesc)>> {
    get_vec(reader, |reader| {
        Ok((
            ObjectId::from_raw(reader.u32()?),
            super::resource::ArgumentTableDesc::decode(reader)?,
        ))
    })
}
