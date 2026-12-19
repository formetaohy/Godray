use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_image::PixelFormat;

use super::get_f32x4;
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeapType {
    Default,
    Upload,
    Readback,
    Custom {
        cpu_page_property: u32,
        memory_pool: u32,
    },
    GpuUpload,
}

impl HeapType {
    pub const fn code(self) -> u8 {
        match self {
            Self::Default => 0,
            Self::Upload => 1,
            Self::Readback => 2,
            Self::Custom { .. } => 3,
            Self::GpuUpload => 4,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Upload => "upload",
            Self::Readback => "readback",
            Self::Custom { .. } => "custom",
            Self::GpuUpload => "gpuUpload",
        }
    }

    pub const fn is_cpu_accessible(self) -> bool {
        match self {
            Self::Upload | Self::Readback => true,
            Self::Custom {
                cpu_page_property, ..
            } => cpu_page_property == 2 || cpu_page_property == 3,
            Self::Default | Self::GpuUpload => false,
        }
    }

    pub const fn is_cpu_write_combine(self) -> bool {
        match self {
            Self::Upload => true,
            Self::Custom {
                cpu_page_property, ..
            } => cpu_page_property == 2,
            Self::Default | Self::Readback | Self::GpuUpload => false,
        }
    }

    pub const fn is_cpu_write_back(self) -> bool {
        match self {
            Self::Readback => true,
            Self::Custom {
                cpu_page_property, ..
            } => cpu_page_property == 3,
            Self::Default | Self::Upload | Self::GpuUpload => false,
        }
    }

    pub const fn is_device_local(self) -> bool {
        match self {
            Self::Default => true,
            Self::Custom {
                cpu_page_property, ..
            } => cpu_page_property == 1,
            Self::Upload | Self::Readback | Self::GpuUpload => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureDimension {
    Texture1D,
    Texture2D,
    Texture3D,
}

impl TextureDimension {
    pub const fn code(self) -> u8 {
        match self {
            Self::Texture1D => 0,
            Self::Texture2D => 1,
            Self::Texture3D => 2,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Texture1D),
            1 => Some(Self::Texture2D),
            2 => Some(Self::Texture3D),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Texture1D => "texture1d",
            Self::Texture2D => "texture2d",
            Self::Texture3D => "texture3d",
        }
    }
}

pub const TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE: u32 = 2;
pub const TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE: u32 = 3;
pub const TEXTURE_LAYOUT_GUID: u32 = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct TextureDesc {
    pub dimension: TextureDimension,
    pub width: u64,
    pub height: u32,
    pub depth_or_array_size: u16,
    pub mip_levels: u16,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: u32,
    pub layout_guid: Option<[u8; 16]>,
    pub sampler_feedback_mip_region: [u32; 3],
}

impl TextureDesc {
    pub fn guid_layout(&self) -> Option<[u8; 16]> {
        (self.layout == TEXTURE_LAYOUT_GUID)
            .then_some(self.layout_guid)
            .flatten()
    }

    pub fn mip_region(&self) -> Option<[u32; 3]> {
        (self.sampler_feedback_mip_region != [0, 0, 0]).then_some(self.sampler_feedback_mip_region)
    }

    fn encode(&self, writer: &mut Writer) {
        writer.u8(self.dimension.code());
        writer.u64(self.width);
        writer.u32(self.height);
        writer.u16(self.depth_or_array_size);
        writer.u16(self.mip_levels);
        writer.u32(self.format);
        writer.u32(self.sample_count);
        writer.u32(self.sample_quality);
        writer.u32(self.layout);
        match self.layout_guid {
            Some(guid) => {
                writer.bool(true);
                for byte in guid {
                    writer.u8(byte);
                }
            }
            None => writer.bool(false),
        }
        for component in self.sampler_feedback_mip_region {
            writer.u32(component);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let code = reader.u8()?;
        let dimension = TextureDimension::from_code(code).ok_or(Error::UnknownTag {
            kind: "direct3d texture dimension",
            value: u32::from(code),
        })?;
        let width = reader.u64()?;
        let height = reader.u32()?;
        let depth_or_array_size = reader.u16()?;
        let mip_levels = reader.u16()?;
        let format = reader.u32()?;
        let sample_count = reader.u32()?;
        let sample_quality = reader.u32()?;
        let layout = reader.u32()?;
        let layout_guid = if reader.bool()? {
            let mut guid = [0u8; 16];
            for byte in &mut guid {
                *byte = reader.u8()?;
            }
            Some(guid)
        } else {
            None
        };
        Ok(Self {
            dimension,
            width,
            height,
            depth_or_array_size,
            mip_levels,
            format,
            sample_count,
            sample_quality,
            layout,
            layout_guid,
            sampler_feedback_mip_region: [reader.u32()?, reader.u32()?, reader.u32()?],
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResourceClear {
    Color {
        format: u32,
        value: [f32; 4],
    },
    DepthStencil {
        format: u32,
        depth: f32,
        stencil: u8,
    },
}

impl ResourceClear {
    pub(crate) fn encode(self, writer: &mut Writer) {
        match self {
            Self::Color { format, value } => {
                writer.u8(0);
                writer.u32(format);
                for component in value {
                    writer.f32(component);
                }
            }
            Self::DepthStencil {
                format,
                depth,
                stencil,
            } => {
                writer.u8(1);
                writer.u32(format);
                writer.f32(depth);
                writer.u8(stencil);
            }
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Color {
                format: reader.u32()?,
                value: get_f32x4(reader)?,
            }),
            1 => Ok(Self::DepthStencil {
                format: reader.u32()?,
                depth: reader.f32()?,
                stencil: reader.u8()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d resource clear",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResourceKind {
    Buffer { size: u64 },
    Texture(TextureDesc),
}

impl ResourceKind {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Buffer { .. } => "buffer",
            Self::Texture(texture) => texture.dimension.name(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourcePlacement {
    Committed,
    Placed { heap: ObjectId, offset: u64 },
    Reserved,
}

impl ResourcePlacement {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Committed => writer.u8(0),
            Self::Placed { heap, offset } => {
                writer.u8(1);
                writer.u32(heap.raw());
                writer.u64(offset);
            }
            Self::Reserved => writer.u8(2),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Committed),
            1 => Ok(Self::Placed {
                heap: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
            }),
            2 => Ok(Self::Reserved),
            value => Err(Error::UnknownTag {
                kind: "direct3d resource placement",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtectedSessionDesc {
    pub node_mask: u32,
    pub flags: u32,
    pub protection_type: Option<u128>,
}

impl ProtectedSessionDesc {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.node_mask);
        writer.u32(self.flags);
        match self.protection_type {
            Some(value) => {
                writer.bool(true);
                writer.u64(value as u64);
                writer.u64((value >> 64) as u64);
            }
            None => writer.bool(false),
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let node_mask = reader.u32()?;
        let flags = reader.u32()?;
        let protection_type = if reader.bool()? {
            let low = reader.u64()?;
            let high = reader.u64()?;
            Some(u128::from(low) | (u128::from(high) << 64))
        } else {
            None
        };
        Ok(Self {
            node_mask,
            flags,
            protection_type,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapDesc {
    pub size: u64,
    pub heap_type: u32,
    pub cpu_page_property: u32,
    pub memory_pool: u32,
    pub creation_node_mask: u32,
    pub visible_node_mask: u32,
    pub alignment: u64,
    pub flags: u32,
}

impl HeapDesc {
    pub fn encode(self, writer: &mut Writer) {
        writer.u64(self.size);
        writer.u32(self.heap_type);
        writer.u32(self.cpu_page_property);
        writer.u32(self.memory_pool);
        writer.u32(self.creation_node_mask);
        writer.u32(self.visible_node_mask);
        writer.u64(self.alignment);
        writer.u32(self.flags);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            size: reader.u64()?,
            heap_type: reader.u32()?,
            cpu_page_property: reader.u32()?,
            memory_pool: reader.u32()?,
            creation_node_mask: reader.u32()?,
            visible_node_mask: reader.u32()?,
            alignment: reader.u64()?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceDesc {
    pub name: String,
    pub heap: HeapType,
    pub heap_flags: u32,
    pub alignment: u64,
    pub flags: u32,
    pub initial_state: u32,
    pub initial_layout: Option<u32>,
    pub castable_formats: Vec<u32>,
    pub clear: Option<ResourceClear>,
    pub kind: ResourceKind,
    pub placement: ResourcePlacement,
}

pub const RESOURCE_FLAG_ALLOW_DEPTH_STENCIL: u32 = 0x2;
pub const RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS: u32 = 0x4;
pub const RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE: u32 = 0x100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DepthUavSupport {
    pub supported: bool,
    pub d32s8_interleaved: bool,
}

impl DepthUavSupport {
    pub fn encode(self, writer: &mut Writer) {
        writer.bool(self.supported);
        writer.bool(self.d32s8_interleaved);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            supported: reader.bool()?,
            d32s8_interleaved: reader.bool()?,
        })
    }
}

impl ResourceDesc {
    pub fn allows_unordered_access(&self) -> bool {
        self.flags & RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS != 0
    }

    pub fn is_depth_stencil(&self) -> bool {
        self.flags & RESOURCE_FLAG_ALLOW_DEPTH_STENCIL != 0
            && self.pixel_format().is_some_and(|format| format.is_depth())
    }

    pub fn supports_depth_uav(&self) -> bool {
        let ResourceKind::Texture(texture) = &self.kind else {
            return false;
        };
        self.allows_unordered_access()
            && self.is_depth_stencil()
            && texture.sample_count <= 1
            && texture.dimension != TextureDimension::Texture3D
            && matches!(
                self.pixel_format(),
                Some(PixelFormat::D16Unorm | PixelFormat::D32Sfloat | PixelFormat::D32SfloatS8Uint)
            )
    }

    pub fn pixel_format(&self) -> Option<PixelFormat> {
        match &self.kind {
            ResourceKind::Buffer { .. } => None,
            ResourceKind::Texture(texture) => PixelFormat::from_dxgi_resource_code(
                texture.format,
                self.flags & RESOURCE_FLAG_ALLOW_DEPTH_STENCIL != 0,
            ),
        }
    }

    pub fn sample_count(&self) -> u32 {
        match &self.kind {
            ResourceKind::Buffer { .. } => 1,
            ResourceKind::Texture(texture) => texture.sample_count.max(1),
        }
    }

    pub fn plane_count(&self) -> u32 {
        match &self.kind {
            ResourceKind::Buffer { .. } => 1,
            ResourceKind::Texture(_) => {
                let Some(format) = self.pixel_format() else {
                    return 1;
                };
                if let Some(planes) = format.plane_count() {
                    return planes;
                }
                if format.combines_depth_stencil() {
                    return 2;
                }
                1
            }
        }
    }

    pub fn subresource_count(&self) -> u32 {
        match &self.kind {
            ResourceKind::Buffer { .. } => 1,
            ResourceKind::Texture(texture) => {
                let mips = u32::from(texture.mip_levels.max(1));
                let planes = self.plane_count();
                match texture.dimension {
                    TextureDimension::Texture3D => mips,
                    TextureDimension::Texture1D | TextureDimension::Texture2D => {
                        let layers = u32::from(texture.depth_or_array_size.max(1));
                        if texture.sample_count > 1 {
                            layers.saturating_mul(planes)
                        } else {
                            mips.saturating_mul(layers).saturating_mul(planes)
                        }
                    }
                }
            }
        }
    }

    pub fn buffer_size(&self) -> Option<u64> {
        match self.kind {
            ResourceKind::Buffer { size } => Some(size),
            ResourceKind::Texture(_) => None,
        }
    }

    pub fn is_buffer(&self) -> bool {
        matches!(self.kind, ResourceKind::Buffer { .. })
    }

    pub fn is_texture(&self) -> bool {
        matches!(self.kind, ResourceKind::Texture(_))
    }

    pub fn is_acceleration_structure_buffer(&self) -> bool {
        self.is_buffer() && self.flags & RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE != 0
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u8(self.heap.code());
        if let HeapType::Custom {
            cpu_page_property,
            memory_pool,
        } = self.heap
        {
            writer.u32(cpu_page_property);
            writer.u32(memory_pool);
        }
        writer.u32(self.heap_flags);
        writer.u64(self.alignment);
        writer.u32(self.flags);
        writer.u32(self.initial_state);
        match self.initial_layout {
            Some(layout) => {
                writer.bool(true);
                writer.u32(layout);
            }
            None => writer.bool(false),
        }
        writer.count(self.castable_formats.len())?;
        for format in &self.castable_formats {
            writer.u32(*format);
        }
        match self.clear {
            Some(clear) => {
                writer.bool(true);
                clear.encode(writer);
            }
            None => writer.bool(false),
        }
        match &self.kind {
            ResourceKind::Buffer { size } => {
                writer.u8(0);
                writer.u64(*size);
            }
            ResourceKind::Texture(texture) => {
                writer.u8(1);
                texture.encode(writer);
            }
        }
        self.placement.encode(writer);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let name = reader.string()?;
        let heap_code = reader.u8()?;
        let heap = match heap_code {
            0 => HeapType::Default,
            1 => HeapType::Upload,
            2 => HeapType::Readback,
            3 => HeapType::Custom {
                cpu_page_property: reader.u32()?,
                memory_pool: reader.u32()?,
            },
            4 => HeapType::GpuUpload,
            _ => {
                return Err(Error::UnknownTag {
                    kind: "direct3d buffer heap",
                    value: u32::from(heap_code),
                });
            }
        };
        let heap_flags = reader.u32()?;
        let alignment = reader.u64()?;
        let flags = reader.u32()?;
        let initial_state = reader.u32()?;
        let initial_layout = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let castable_count = reader.count()?;
        let mut castable_formats = Vec::with_capacity(castable_count.min(1 << 16));
        for _ in 0..castable_count {
            castable_formats.push(reader.u32()?);
        }
        let clear = if reader.bool()? {
            Some(ResourceClear::decode(reader)?)
        } else {
            None
        };
        let kind = match reader.u8()? {
            0 => ResourceKind::Buffer {
                size: reader.u64()?,
            },
            1 => ResourceKind::Texture(TextureDesc::decode(reader)?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "direct3d resource kind",
                    value: u32::from(value),
                });
            }
        };
        let placement = ResourcePlacement::decode(reader)?;
        Ok(Self {
            name,
            heap,
            heap_flags,
            alignment,
            flags,
            initial_state,
            initial_layout,
            castable_formats,
            clear,
            kind,
            placement,
        })
    }
}
