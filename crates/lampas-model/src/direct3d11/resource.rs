use lampas_core::binary::{Reader, Writer};
use lampas_image::PixelFormat;

use crate::error::{Error, Result};

pub const BIND_DEPTH_STENCIL: u32 = 0x40;

pub const TEXTURE_LAYOUT_UNDEFINED: u32 = 0;
pub const TEXTURE_LAYOUT_ROW_MAJOR: u32 = 1;
pub const TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferDesc {
    pub byte_width: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
    pub structure_byte_stride: u32,
}

impl BufferDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.u32(self.byte_width);
        writer.u32(self.usage);
        writer.u32(self.bind_flags);
        writer.u32(self.cpu_access_flags);
        writer.u32(self.misc_flags);
        writer.u32(self.structure_byte_stride);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            byte_width: reader.u32()?,
            usage: reader.u32()?,
            bind_flags: reader.u32()?,
            cpu_access_flags: reader.u32()?,
            misc_flags: reader.u32()?,
            structure_byte_stride: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texture1DDesc {
    pub width: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
}

impl Texture1DDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.mip_levels);
        writer.u32(self.array_size);
        writer.u32(self.format);
        writer.u32(self.usage);
        writer.u32(self.bind_flags);
        writer.u32(self.cpu_access_flags);
        writer.u32(self.misc_flags);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            mip_levels: reader.u32()?,
            array_size: reader.u32()?,
            format: reader.u32()?,
            usage: reader.u32()?,
            bind_flags: reader.u32()?,
            cpu_access_flags: reader.u32()?,
            misc_flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texture2DDesc {
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
    pub layout: u32,
}

impl Texture2DDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.mip_levels);
        writer.u32(self.array_size);
        writer.u32(self.format);
        writer.u32(self.sample_count);
        writer.u32(self.sample_quality);
        writer.u32(self.usage);
        writer.u32(self.bind_flags);
        writer.u32(self.cpu_access_flags);
        writer.u32(self.misc_flags);
        writer.u32(self.layout);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            height: reader.u32()?,
            mip_levels: reader.u32()?,
            array_size: reader.u32()?,
            format: reader.u32()?,
            sample_count: reader.u32()?,
            sample_quality: reader.u32()?,
            usage: reader.u32()?,
            bind_flags: reader.u32()?,
            cpu_access_flags: reader.u32()?,
            misc_flags: reader.u32()?,
            layout: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texture3DDesc {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mip_levels: u32,
    pub format: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
    pub layout: u32,
}

impl Texture3DDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.depth);
        writer.u32(self.mip_levels);
        writer.u32(self.format);
        writer.u32(self.usage);
        writer.u32(self.bind_flags);
        writer.u32(self.cpu_access_flags);
        writer.u32(self.misc_flags);
        writer.u32(self.layout);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            height: reader.u32()?,
            depth: reader.u32()?,
            mip_levels: reader.u32()?,
            format: reader.u32()?,
            usage: reader.u32()?,
            bind_flags: reader.u32()?,
            cpu_access_flags: reader.u32()?,
            misc_flags: reader.u32()?,
            layout: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Buffer(BufferDesc),
    Texture1D(Texture1DDesc),
    Texture2D(Texture2DDesc),
    Texture3D(Texture3DDesc),
}

impl ResourceKind {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Buffer(_) => "buffer",
            Self::Texture1D(_) => "texture1d",
            Self::Texture2D(_) => "texture2d",
            Self::Texture3D(_) => "texture3d",
        }
    }

    pub fn pixel_format(&self) -> Option<PixelFormat> {
        let (format, bind_flags) = match self {
            Self::Buffer(_) => return None,
            Self::Texture1D(texture) => (texture.format, texture.bind_flags),
            Self::Texture2D(texture) => (texture.format, texture.bind_flags),
            Self::Texture3D(texture) => (texture.format, texture.bind_flags),
        };
        PixelFormat::from_dxgi_resource_code(format, bind_flags & BIND_DEPTH_STENCIL != 0)
    }

    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Buffer(desc) => {
                writer.u8(0);
                desc.encode(writer);
            }
            Self::Texture1D(desc) => {
                writer.u8(1);
                desc.encode(writer);
            }
            Self::Texture2D(desc) => {
                writer.u8(2);
                desc.encode(writer);
            }
            Self::Texture3D(desc) => {
                writer.u8(3);
                desc.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Buffer(BufferDesc::decode(reader)?)),
            1 => Ok(Self::Texture1D(Texture1DDesc::decode(reader)?)),
            2 => Ok(Self::Texture2D(Texture2DDesc::decode(reader)?)),
            3 => Ok(Self::Texture3D(Texture3DDesc::decode(reader)?)),
            value => Err(Error::UnknownTag {
                kind: "direct3d11 resource kind",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDesc {
    pub kind: ResourceKind,
    pub initial: Option<Vec<u8>>,
}

impl ResourceDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.kind.encode(writer);
        match &self.initial {
            Some(data) => {
                writer.bool(true);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let kind = ResourceKind::decode(reader)?;
        let initial = if reader.bool()? {
            Some(reader.bytes()?)
        } else {
            None
        };
        Ok(Self { kind, initial })
    }
}
