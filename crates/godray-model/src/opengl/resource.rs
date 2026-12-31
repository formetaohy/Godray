use godray_core::binary::{Reader, Writer};
use godray_image::PixelFormat;

use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    TessControl,
    TessEvaluation,
    Geometry,
    Fragment,
    Compute,
}

impl ShaderStage {
    pub const fn code(self) -> u8 {
        match self {
            Self::Vertex => 0,
            Self::TessControl => 1,
            Self::TessEvaluation => 2,
            Self::Geometry => 3,
            Self::Fragment => 4,
            Self::Compute => 5,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Vertex),
            1 => Some(Self::TessControl),
            2 => Some(Self::TessEvaluation),
            3 => Some(Self::Geometry),
            4 => Some(Self::Fragment),
            5 => Some(Self::Compute),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Vertex => "vertex",
            Self::TessControl => "tessellation-control",
            Self::TessEvaluation => "tessellation-evaluation",
            Self::Geometry => "geometry",
            Self::Fragment => "fragment",
            Self::Compute => "compute",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureTarget {
    Texture1D,
    Texture2D,
    Texture3D,
    TextureRectangle,
    TextureCubeMap,
    Texture1DArray,
    Texture2DArray,
    TextureCubeMapArray,
    Texture2DMultisample,
    Texture2DMultisampleArray,
    TextureBuffer,
}

impl TextureTarget {
    pub const fn code(self) -> u8 {
        match self {
            Self::Texture1D => 0,
            Self::Texture2D => 1,
            Self::Texture3D => 2,
            Self::TextureRectangle => 3,
            Self::TextureCubeMap => 4,
            Self::Texture1DArray => 5,
            Self::Texture2DArray => 6,
            Self::TextureCubeMapArray => 7,
            Self::Texture2DMultisample => 8,
            Self::Texture2DMultisampleArray => 9,
            Self::TextureBuffer => 10,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Texture1D),
            1 => Some(Self::Texture2D),
            2 => Some(Self::Texture3D),
            3 => Some(Self::TextureRectangle),
            4 => Some(Self::TextureCubeMap),
            5 => Some(Self::Texture1DArray),
            6 => Some(Self::Texture2DArray),
            7 => Some(Self::TextureCubeMapArray),
            8 => Some(Self::Texture2DMultisample),
            9 => Some(Self::Texture2DMultisampleArray),
            10 => Some(Self::TextureBuffer),
            _ => None,
        }
    }

    pub const fn kind_name(self) -> &'static str {
        match self {
            Self::Texture1D | Self::Texture1DArray => "texture1d",
            Self::Texture3D => "texture3d",
            Self::TextureCubeMap | Self::TextureCubeMapArray => "texturecube",
            Self::TextureRectangle => "texturerect",
            Self::TextureBuffer => "buffer-texture",
            Self::Texture2D
            | Self::Texture2DArray
            | Self::Texture2DMultisample
            | Self::Texture2DMultisampleArray => "texture2d",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferDesc {
    pub size: u64,
    pub usage: u32,
}

impl BufferDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u64(self.size);
        writer.u32(self.usage);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            size: reader.u64()?,
            usage: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDesc {
    pub target: TextureTarget,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mip_levels: u32,
    pub samples: u32,
    pub internal_format: u32,
    pub pixel_format: Option<PixelFormat>,
}

impl TextureDesc {
    pub fn layers(self) -> u32 {
        match self.target {
            TextureTarget::TextureCubeMap => 6,
            TextureTarget::Texture1DArray | TextureTarget::Texture2DArray => self.depth.max(1),
            TextureTarget::TextureCubeMapArray => self.depth.saturating_mul(6).max(6),
            _ => 1,
        }
    }

    pub fn base_extent(self) -> [u32; 3] {
        match self.target {
            TextureTarget::Texture1D | TextureTarget::Texture1DArray => [self.width.max(1), 1, 1],
            TextureTarget::Texture3D => [self.width.max(1), self.height.max(1), self.depth.max(1)],
            _ => [self.width.max(1), self.height.max(1), 1],
        }
    }

    pub fn volume_layers(self) -> u32 {
        match self.target {
            TextureTarget::Texture3D => 1,
            _ => self.layers(),
        }
    }

    fn encode(self, writer: &mut Writer) {
        writer.u8(self.target.code());
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.depth);
        writer.u32(self.mip_levels);
        writer.u32(self.samples);
        writer.u32(self.internal_format);
        match self.pixel_format {
            Some(format) => {
                writer.bool(true);
                writer.u32(format.vulkan_code());
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let target = TextureTarget::from_code(reader.u8()?).ok_or(crate::Error::UnknownTag {
            kind: "opengl texture target",
            value: 0,
        })?;
        let width = reader.u32()?;
        let height = reader.u32()?;
        let depth = reader.u32()?;
        let mip_levels = reader.u32()?;
        let samples = reader.u32()?;
        let internal_format = reader.u32()?;
        let pixel_format = if reader.bool()? {
            let code = reader.u32()?;
            Some(
                PixelFormat::from_vulkan_code(code).ok_or(crate::Error::UnknownTag {
                    kind: "opengl pixel format",
                    value: code,
                })?,
            )
        } else {
            None
        };
        Ok(Self {
            target,
            width,
            height,
            depth,
            mip_levels,
            samples,
            internal_format,
            pixel_format,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderbufferDesc {
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    pub internal_format: u32,
    pub pixel_format: Option<PixelFormat>,
}

impl RenderbufferDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.samples);
        writer.u32(self.internal_format);
        match self.pixel_format {
            Some(format) => {
                writer.bool(true);
                writer.u32(format.vulkan_code());
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let width = reader.u32()?;
        let height = reader.u32()?;
        let samples = reader.u32()?;
        let internal_format = reader.u32()?;
        let pixel_format = if reader.bool()? {
            let code = reader.u32()?;
            Some(
                PixelFormat::from_vulkan_code(code).ok_or(crate::Error::UnknownTag {
                    kind: "opengl pixel format",
                    value: code,
                })?,
            )
        } else {
            None
        };
        Ok(Self {
            width,
            height,
            samples,
            internal_format,
            pixel_format,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShaderDesc {
    pub stage: ShaderStage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplerDesc {
    pub min_filter: u32,
    pub mag_filter: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
    pub wrap_r: u32,
    pub compare_mode: u32,
    pub compare_func: u32,
}

impl SamplerDesc {
    pub fn default_state() -> Self {
        Self {
            min_filter: 0x2600,
            mag_filter: 0x2600,
            wrap_s: 0x2901,
            wrap_t: 0x2901,
            wrap_r: 0x2901,
            compare_mode: 0,
            compare_func: 0x0203,
        }
    }

    fn encode(self, writer: &mut Writer) {
        writer.u32(self.min_filter);
        writer.u32(self.mag_filter);
        writer.u32(self.wrap_s);
        writer.u32(self.wrap_t);
        writer.u32(self.wrap_r);
        writer.u32(self.compare_mode);
        writer.u32(self.compare_func);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            min_filter: reader.u32()?,
            mag_filter: reader.u32()?,
            wrap_s: reader.u32()?,
            wrap_t: reader.u32()?,
            wrap_r: reader.u32()?,
            compare_mode: reader.u32()?,
            compare_func: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramebufferDesc {
    pub default: bool,
}

impl FramebufferDesc {
    fn encode(self, writer: &mut Writer) {
        writer.bool(self.default);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            default: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryDesc {
    pub target: u32,
}

impl QueryDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.target);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            target: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Buffer(BufferDesc),
    Texture(TextureDesc),
    Renderbuffer(RenderbufferDesc),
    Shader(ShaderDesc),
    Program,
    VertexArray,
    Framebuffer(FramebufferDesc),
    Sampler(SamplerDesc),
    Query(QueryDesc),
    Sync,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDesc {
    pub kind: ResourceKind,
}

impl ResourceDesc {
    pub fn is_buffer(&self) -> bool {
        matches!(self.kind, ResourceKind::Buffer(_))
    }

    pub fn is_texture(&self) -> bool {
        matches!(self.kind, ResourceKind::Texture(_))
    }

    pub fn buffer_size(&self) -> Option<u64> {
        match &self.kind {
            ResourceKind::Buffer(buffer) => Some(buffer.size),
            _ => None,
        }
    }

    pub fn pixel_format(&self) -> Option<PixelFormat> {
        match &self.kind {
            ResourceKind::Texture(texture) => texture.pixel_format,
            ResourceKind::Renderbuffer(renderbuffer) => renderbuffer.pixel_format,
            _ => None,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match &self.kind {
            ResourceKind::Buffer(_) => "buffer",
            ResourceKind::Texture(texture) => texture.target.kind_name(),
            ResourceKind::Renderbuffer(_) => "renderbuffer",
            ResourceKind::Shader(_) => "shader",
            ResourceKind::Program => "program",
            ResourceKind::VertexArray => "vertex-array",
            ResourceKind::Framebuffer(_) => "framebuffer",
            ResourceKind::Sampler(_) => "sampler",
            ResourceKind::Query(_) => "query",
            ResourceKind::Sync => "sync",
        }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match &self.kind {
            ResourceKind::Buffer(buffer) => {
                writer.u8(0);
                buffer.encode(writer);
            }
            ResourceKind::Texture(texture) => {
                writer.u8(1);
                texture.encode(writer);
            }
            ResourceKind::Renderbuffer(renderbuffer) => {
                writer.u8(2);
                renderbuffer.encode(writer);
            }
            ResourceKind::Shader(shader) => {
                writer.u8(3);
                writer.u8(shader.stage.code());
            }
            ResourceKind::Program => writer.u8(4),
            ResourceKind::VertexArray => writer.u8(5),
            ResourceKind::Framebuffer(framebuffer) => {
                writer.u8(6);
                framebuffer.encode(writer);
            }
            ResourceKind::Sampler(sampler) => {
                writer.u8(7);
                sampler.encode(writer);
            }
            ResourceKind::Query(query) => {
                writer.u8(8);
                query.encode(writer);
            }
            ResourceKind::Sync => writer.u8(9),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        let kind = match tag {
            0 => ResourceKind::Buffer(BufferDesc::decode(reader)?),
            1 => ResourceKind::Texture(TextureDesc::decode(reader)?),
            2 => ResourceKind::Renderbuffer(RenderbufferDesc::decode(reader)?),
            3 => ResourceKind::Shader(ShaderDesc {
                stage: ShaderStage::from_code(reader.u8()?).ok_or(crate::Error::UnknownTag {
                    kind: "opengl shader stage",
                    value: 0,
                })?,
            }),
            4 => ResourceKind::Program,
            5 => ResourceKind::VertexArray,
            6 => ResourceKind::Framebuffer(FramebufferDesc::decode(reader)?),
            7 => ResourceKind::Sampler(SamplerDesc::decode(reader)?),
            8 => ResourceKind::Query(QueryDesc::decode(reader)?),
            9 => ResourceKind::Sync,
            value => {
                return Err(crate::Error::UnknownTag {
                    kind: "opengl resource kind",
                    value: u32::from(value),
                });
            }
        };
        Ok(Self { kind })
    }
}
