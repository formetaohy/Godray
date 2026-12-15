use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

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
pub enum ResourceKind {
    Buffer(BufferDesc),
    Texture(TextureDesc),
}

impl ResourceKind {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Buffer(_) => "buffer",
            Self::Texture(_) => "texture",
        }
    }

    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Buffer(desc) => {
                writer.u8(0);
                desc.encode(writer);
            }
            Self::Texture(desc) => {
                writer.u8(1);
                desc.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Buffer(BufferDesc::decode(reader)?)),
            1 => Ok(Self::Texture(TextureDesc::decode(reader)?)),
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
        self.kind.encode(writer);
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
