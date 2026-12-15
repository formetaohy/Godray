use lampas_core::binary::{Reader, Writer};

use super::address::{
    BufferAddress, BufferRange, BufferRangeStride, BufferStride, get_optional_buffer_address,
    get_optional_buffer_range, get_optional_buffer_range_stride, put_optional_buffer_address,
    put_optional_buffer_range, put_optional_buffer_range_stride,
};
use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrianglesGeometry {
    pub transform: Option<BufferAddress>,
    pub index_format: u32,
    pub vertex_format: u32,
    pub index_count: u32,
    pub vertex_count: u32,
    pub index_buffer: Option<BufferAddress>,
    pub vertex_buffer: Option<BufferStride>,
}

impl TrianglesGeometry {
    fn encode(&self, writer: &mut Writer) {
        put_optional_buffer_address(writer, self.transform);
        writer.u32(self.index_format);
        writer.u32(self.vertex_format);
        writer.u32(self.index_count);
        writer.u32(self.vertex_count);
        put_optional_buffer_address(writer, self.index_buffer);
        match self.vertex_buffer {
            Some(buffer) => {
                writer.bool(true);
                buffer.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            transform: get_optional_buffer_address(reader)?,
            index_format: reader.u32()?,
            vertex_format: reader.u32()?,
            index_count: reader.u32()?,
            vertex_count: reader.u32()?,
            index_buffer: get_optional_buffer_address(reader)?,
            vertex_buffer: if reader.bool()? {
                Some(BufferStride::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AabbGeometry {
    pub count: u64,
    pub aabbs: Option<BufferStride>,
}

impl AabbGeometry {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.count);
        match self.aabbs {
            Some(buffer) => {
                writer.bool(true);
                buffer.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            count: reader.u64()?,
            aabbs: if reader.bool()? {
                Some(BufferStride::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccelerationStructureGeometry {
    Triangles {
        flags: u32,
        triangles: TrianglesGeometry,
    },
    Aabbs {
        flags: u32,
        aabbs: AabbGeometry,
    },
}

impl AccelerationStructureGeometry {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Triangles { flags, triangles } => {
                writer.u8(0);
                writer.u32(*flags);
                triangles.encode(writer);
            }
            Self::Aabbs { flags, aabbs } => {
                writer.u8(1);
                writer.u32(*flags);
                aabbs.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Triangles {
                flags: reader.u32()?,
                triangles: TrianglesGeometry::decode(reader)?,
            }),
            1 => Ok(Self::Aabbs {
                flags: reader.u32()?,
                aabbs: AabbGeometry::decode(reader)?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d acceleration structure geometry",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccelerationStructureInputs {
    TopLevel {
        flags: u32,
        descs_layout: u32,
        num_descs: u32,
        instance_descs: Option<BufferAddress>,
    },
    BottomLevel {
        flags: u32,
        descs_layout: u32,
        geometries: Vec<AccelerationStructureGeometry>,
    },
}

impl AccelerationStructureInputs {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::TopLevel {
                flags,
                descs_layout,
                num_descs,
                instance_descs,
            } => {
                writer.u8(0);
                writer.u32(*flags);
                writer.u32(*descs_layout);
                writer.u32(*num_descs);
                put_optional_buffer_address(writer, *instance_descs);
            }
            Self::BottomLevel {
                flags,
                descs_layout,
                geometries,
            } => {
                writer.u8(1);
                writer.u32(*flags);
                writer.u32(*descs_layout);
                writer.count(geometries.len())?;
                for geometry in geometries {
                    geometry.encode(writer);
                }
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::TopLevel {
                flags: reader.u32()?,
                descs_layout: reader.u32()?,
                num_descs: reader.u32()?,
                instance_descs: get_optional_buffer_address(reader)?,
            }),
            1 => {
                let flags = reader.u32()?;
                let descs_layout = reader.u32()?;
                let count = reader.count()?;
                let mut geometries = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    geometries.push(AccelerationStructureGeometry::decode(reader)?);
                }
                Ok(Self::BottomLevel {
                    flags,
                    descs_layout,
                    geometries,
                })
            }
            value => Err(Error::UnknownTag {
                kind: "direct3d acceleration structure inputs",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostbuildInfo {
    pub destination: BufferAddress,
    pub info_type: u32,
}

impl PostbuildInfo {
    pub fn encode(self, writer: &mut Writer) {
        self.destination.encode(writer);
        writer.u32(self.info_type);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: BufferAddress::decode(reader)?,
            info_type: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccelerationStructureBuild {
    pub destination: BufferAddress,
    pub inputs: AccelerationStructureInputs,
    pub source: Option<BufferAddress>,
    pub scratch: Option<BufferAddress>,
    pub postbuild: Vec<PostbuildInfo>,
}

impl AccelerationStructureBuild {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.destination.encode(writer);
        self.inputs.encode(writer)?;
        put_optional_buffer_address(writer, self.source);
        put_optional_buffer_address(writer, self.scratch);
        writer.count(self.postbuild.len())?;
        for info in &self.postbuild {
            info.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let destination = BufferAddress::decode(reader)?;
        let inputs = AccelerationStructureInputs::decode(reader)?;
        let source = get_optional_buffer_address(reader)?;
        let scratch = get_optional_buffer_address(reader)?;
        let count = reader.count()?;
        let mut postbuild = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            postbuild.push(PostbuildInfo::decode(reader)?);
        }
        Ok(Self {
            destination,
            inputs,
            source,
            scratch,
            postbuild,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccelerationStructureCopy {
    pub destination: BufferAddress,
    pub source: BufferAddress,
    pub mode: u32,
}

impl AccelerationStructureCopy {
    pub fn encode(&self, writer: &mut Writer) {
        self.destination.encode(writer);
        self.source.encode(writer);
        writer.u32(self.mode);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: BufferAddress::decode(reader)?,
            source: BufferAddress::decode(reader)?,
            mode: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccelerationStructureEmit {
    pub destination: BufferAddress,
    pub info_type: u32,
    pub sources: Vec<BufferAddress>,
}

impl AccelerationStructureEmit {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.destination.encode(writer);
        writer.u32(self.info_type);
        writer.count(self.sources.len())?;
        for source in &self.sources {
            source.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let destination = BufferAddress::decode(reader)?;
        let info_type = reader.u32()?;
        let count = reader.count()?;
        let mut sources = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            sources.push(BufferAddress::decode(reader)?);
        }
        Ok(Self {
            destination,
            info_type,
            sources,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchRaysDesc {
    pub ray_generation: Option<BufferRange>,
    pub miss: Option<BufferRangeStride>,
    pub hit_group: Option<BufferRangeStride>,
    pub callable: Option<BufferRangeStride>,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

impl DispatchRaysDesc {
    pub fn encode(&self, writer: &mut Writer) {
        put_optional_buffer_range(writer, self.ray_generation);
        put_optional_buffer_range_stride(writer, self.miss);
        put_optional_buffer_range_stride(writer, self.hit_group);
        put_optional_buffer_range_stride(writer, self.callable);
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.depth);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            ray_generation: get_optional_buffer_range(reader)?,
            miss: get_optional_buffer_range_stride(reader)?,
            hit_group: get_optional_buffer_range_stride(reader)?,
            callable: get_optional_buffer_range_stride(reader)?,
            width: reader.u32()?,
            height: reader.u32()?,
            depth: reader.u32()?,
        })
    }
}
