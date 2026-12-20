use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use super::address::{BufferAddress, get_optional_buffer_address, put_optional_buffer_address};
use super::{get_option_object, put_f32x4, put_option_object};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DescriptorRef {
    pub heap: ObjectId,
    pub index: u32,
}

impl DescriptorRef {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.heap.raw());
        writer.u32(self.index);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            heap: ObjectId::from_raw(reader.u32()?),
            index: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptorHeapDesc {
    pub heap_type: u32,
    pub num_descriptors: u32,
    pub flags: u32,
    pub node_mask: u32,
    pub gpu_start: u64,
    pub increment: u32,
}

impl DescriptorHeapDesc {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.heap_type);
        writer.u32(self.num_descriptors);
        writer.u32(self.flags);
        writer.u32(self.node_mask);
        writer.u64(self.gpu_start);
        writer.u32(self.increment);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let heap_type = reader.u32()?;
        let num_descriptors = reader.u32()?;
        let flags = reader.u32()?;
        let node_mask = reader.u32()?;
        let (gpu_start, increment) = if reader.remaining() >= 12 {
            (reader.u64()?, reader.u32()?)
        } else {
            (0, 0)
        };
        Ok(Self {
            heap_type,
            num_descriptors,
            flags,
            node_mask,
            gpu_start,
            increment,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SrvDimension {
    Buffer {
        first_element: u64,
        num_elements: u32,
        structure_byte_stride: u32,
        flags: u32,
    },
    BufferByteOffset {
        offset: u64,
        size: u64,
        structure_byte_stride: u32,
        flags: u32,
    },
    Texture1D {
        most_detailed_mip: u32,
        mip_levels: u32,
        resource_min_lod_clamp: f32,
    },
    Texture1DArray {
        most_detailed_mip: u32,
        mip_levels: u32,
        first_array_slice: u32,
        array_size: u32,
        resource_min_lod_clamp: f32,
    },
    Texture2D {
        most_detailed_mip: u32,
        mip_levels: u32,
        plane_slice: u32,
        resource_min_lod_clamp: f32,
    },
    Texture2DArray {
        most_detailed_mip: u32,
        mip_levels: u32,
        first_array_slice: u32,
        array_size: u32,
        plane_slice: u32,
        resource_min_lod_clamp: f32,
    },
    Texture2DMs,
    Texture2DMsArray {
        first_array_slice: u32,
        array_size: u32,
    },
    Texture3D {
        most_detailed_mip: u32,
        mip_levels: u32,
        resource_min_lod_clamp: f32,
    },
    TextureCube {
        most_detailed_mip: u32,
        mip_levels: u32,
        resource_min_lod_clamp: f32,
    },
    TextureCubeArray {
        most_detailed_mip: u32,
        mip_levels: u32,
        first_2d_array_face: u32,
        num_cubes: u32,
        resource_min_lod_clamp: f32,
    },
    AccelerationStructure {
        location: Option<BufferAddress>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SrvDesc {
    pub format: u32,
    pub component_mapping: u32,
    pub dimension: SrvDimension,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UavDimension {
    Buffer {
        first_element: u64,
        num_elements: u32,
        structure_byte_stride: u32,
        counter_offset: u64,
        flags: u32,
    },
    BufferByteOffset {
        offset: u64,
        size: u64,
        structure_byte_stride: u32,
        counter_offset: u64,
        flags: u32,
    },
    Texture1D {
        mip_slice: u32,
    },
    Texture1DArray {
        mip_slice: u32,
        first_array_slice: u32,
        array_size: u32,
    },
    Texture2D {
        mip_slice: u32,
        plane_slice: u32,
    },
    Texture2DArray {
        mip_slice: u32,
        first_array_slice: u32,
        array_size: u32,
        plane_slice: u32,
    },
    Texture2DMs,
    Texture2DMsArray {
        first_array_slice: u32,
        array_size: u32,
    },
    Texture3D {
        mip_slice: u32,
        first_w_slice: u32,
        w_size: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UavDesc {
    pub format: u32,
    pub dimension: UavDimension,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RtvDimension {
    Buffer {
        first_element: u64,
        num_elements: u32,
    },
    Texture1D {
        mip_slice: u32,
    },
    Texture1DArray {
        mip_slice: u32,
        first_array_slice: u32,
        array_size: u32,
    },
    Texture2D {
        mip_slice: u32,
        plane_slice: u32,
    },
    Texture2DArray {
        mip_slice: u32,
        first_array_slice: u32,
        array_size: u32,
        plane_slice: u32,
    },
    Texture2DMs,
    Texture2DMsArray {
        first_array_slice: u32,
        array_size: u32,
    },
    Texture3D {
        mip_slice: u32,
        first_w_slice: u32,
        w_size: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtvDesc {
    pub format: u32,
    pub dimension: RtvDimension,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DsvDimension {
    Texture1D {
        mip_slice: u32,
    },
    Texture1DArray {
        mip_slice: u32,
        first_array_slice: u32,
        array_size: u32,
    },
    Texture2D {
        mip_slice: u32,
    },
    Texture2DArray {
        mip_slice: u32,
        first_array_slice: u32,
        array_size: u32,
    },
    Texture2DMs,
    Texture2DMsArray {
        first_array_slice: u32,
        array_size: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DsvDesc {
    pub format: u32,
    pub flags: u32,
    pub dimension: DsvDimension,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SamplerBorderColor {
    Float([f32; 4]),
    Uint([u32; 4]),
}

impl SamplerBorderColor {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Float(value) => {
                writer.u8(0);
                put_f32x4(writer, value);
            }
            Self::Uint(value) => {
                writer.u8(1);
                for word in value {
                    writer.u32(word);
                }
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Float([
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
            ])),
            1 => Ok(Self::Uint([
                reader.u32()?,
                reader.u32()?,
                reader.u32()?,
                reader.u32()?,
            ])),
            value => Err(Error::UnknownTag {
                kind: "direct3d sampler border color",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerDesc {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison_func: u32,
    pub border_color: SamplerBorderColor,
    pub min_lod: f32,
    pub max_lod: f32,
    pub flags: u32,
}

impl SamplerDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.filter);
        writer.u32(self.address_u);
        writer.u32(self.address_v);
        writer.u32(self.address_w);
        writer.f32(self.mip_lod_bias);
        writer.u32(self.max_anisotropy);
        writer.u32(self.comparison_func);
        self.border_color.encode(writer);
        writer.f32(self.min_lod);
        writer.f32(self.max_lod);
        writer.u32(self.flags);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            filter: reader.u32()?,
            address_u: reader.u32()?,
            address_v: reader.u32()?,
            address_w: reader.u32()?,
            mip_lod_bias: reader.f32()?,
            max_anisotropy: reader.u32()?,
            comparison_func: reader.u32()?,
            border_color: SamplerBorderColor::decode(reader)?,
            min_lod: reader.f32()?,
            max_lod: reader.f32()?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Descriptor {
    ConstantBufferView {
        buffer: Option<ObjectId>,
        offset: u64,
        size: u32,
    },
    ShaderResourceView {
        resource: Option<ObjectId>,
        desc: Option<SrvDesc>,
    },
    UnorderedAccessView {
        resource: Option<ObjectId>,
        counter_resource: Option<ObjectId>,
        desc: Option<UavDesc>,
    },
    RenderTargetView {
        resource: Option<ObjectId>,
        desc: Option<RtvDesc>,
    },
    DepthStencilView {
        resource: Option<ObjectId>,
        desc: Option<DsvDesc>,
    },
    Sampler(SamplerDesc),
    SamplerFeedbackUnorderedAccessView {
        resource: Option<ObjectId>,
        feedback: Option<ObjectId>,
    },
}

impl Descriptor {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::ConstantBufferView {
                buffer,
                offset,
                size,
            } => {
                writer.u8(0);
                put_option_object(writer, *buffer);
                writer.u64(*offset);
                writer.u32(*size);
            }
            Self::ShaderResourceView { resource, desc } => {
                writer.u8(1);
                put_option_object(writer, *resource);
                put_optional_srv(writer, *desc);
            }
            Self::UnorderedAccessView {
                resource,
                counter_resource,
                desc,
            } => {
                writer.u8(2);
                put_option_object(writer, *resource);
                put_option_object(writer, *counter_resource);
                put_optional_uav(writer, *desc);
            }
            Self::RenderTargetView { resource, desc } => {
                writer.u8(3);
                put_option_object(writer, *resource);
                put_optional_rtv(writer, *desc);
            }
            Self::DepthStencilView { resource, desc } => {
                writer.u8(4);
                put_option_object(writer, *resource);
                put_optional_dsv(writer, *desc);
            }
            Self::Sampler(desc) => {
                writer.u8(5);
                desc.encode(writer);
            }
            Self::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
                writer.u8(6);
                put_option_object(writer, *resource);
                put_option_object(writer, *feedback);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::ConstantBufferView {
                buffer: get_option_object(reader)?,
                offset: reader.u64()?,
                size: reader.u32()?,
            }),
            1 => Ok(Self::ShaderResourceView {
                resource: get_option_object(reader)?,
                desc: get_optional_srv(reader)?,
            }),
            2 => Ok(Self::UnorderedAccessView {
                resource: get_option_object(reader)?,
                counter_resource: get_option_object(reader)?,
                desc: get_optional_uav(reader)?,
            }),
            3 => Ok(Self::RenderTargetView {
                resource: get_option_object(reader)?,
                desc: get_optional_rtv(reader)?,
            }),
            4 => Ok(Self::DepthStencilView {
                resource: get_option_object(reader)?,
                desc: get_optional_dsv(reader)?,
            }),
            5 => Ok(Self::Sampler(SamplerDesc::decode(reader)?)),
            6 => Ok(Self::SamplerFeedbackUnorderedAccessView {
                resource: get_option_object(reader)?,
                feedback: get_option_object(reader)?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d descriptor",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DescriptorWrite {
    pub reference: DescriptorRef,
    pub descriptor: Option<Descriptor>,
}

impl DescriptorWrite {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.reference.encode(writer);
        match &self.descriptor {
            Some(descriptor) => {
                writer.bool(true);
                descriptor.encode(writer)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let reference = DescriptorRef::decode(reader)?;
        let descriptor = if reader.bool()? {
            Some(Descriptor::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            reference,
            descriptor,
        })
    }
}

fn put_optional_srv(writer: &mut Writer, value: Option<SrvDesc>) {
    match value {
        Some(desc) => {
            writer.bool(true);
            put_srv(writer, desc);
        }
        None => writer.bool(false),
    }
}

fn get_optional_srv(reader: &mut Reader<'_>) -> Result<Option<SrvDesc>> {
    Ok(if reader.bool()? {
        Some(get_srv(reader)?)
    } else {
        None
    })
}

fn put_srv(writer: &mut Writer, desc: SrvDesc) {
    writer.u32(desc.format);
    writer.u32(desc.component_mapping);
    match desc.dimension {
        SrvDimension::Buffer {
            first_element,
            num_elements,
            structure_byte_stride,
            flags,
        } => {
            writer.u8(0);
            writer.u64(first_element);
            writer.u32(num_elements);
            writer.u32(structure_byte_stride);
            writer.u32(flags);
        }
        SrvDimension::Texture1D {
            most_detailed_mip,
            mip_levels,
            resource_min_lod_clamp,
        } => {
            writer.u8(1);
            put_srv_mip(
                writer,
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            );
        }
        SrvDimension::Texture1DArray {
            most_detailed_mip,
            mip_levels,
            first_array_slice,
            array_size,
            resource_min_lod_clamp,
        } => {
            writer.u8(2);
            put_srv_mip(
                writer,
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            );
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        SrvDimension::Texture2D {
            most_detailed_mip,
            mip_levels,
            plane_slice,
            resource_min_lod_clamp,
        } => {
            writer.u8(3);
            put_srv_mip(
                writer,
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            );
            writer.u32(plane_slice);
        }
        SrvDimension::Texture2DArray {
            most_detailed_mip,
            mip_levels,
            first_array_slice,
            array_size,
            plane_slice,
            resource_min_lod_clamp,
        } => {
            writer.u8(4);
            put_srv_mip(
                writer,
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            );
            writer.u32(first_array_slice);
            writer.u32(array_size);
            writer.u32(plane_slice);
        }
        SrvDimension::Texture2DMs => writer.u8(5),
        SrvDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => {
            writer.u8(6);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        SrvDimension::Texture3D {
            most_detailed_mip,
            mip_levels,
            resource_min_lod_clamp,
        } => {
            writer.u8(7);
            put_srv_mip(
                writer,
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            );
        }
        SrvDimension::TextureCube {
            most_detailed_mip,
            mip_levels,
            resource_min_lod_clamp,
        } => {
            writer.u8(8);
            put_srv_mip(
                writer,
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            );
        }
        SrvDimension::TextureCubeArray {
            most_detailed_mip,
            mip_levels,
            first_2d_array_face,
            num_cubes,
            resource_min_lod_clamp,
        } => {
            writer.u8(9);
            put_srv_mip(
                writer,
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            );
            writer.u32(first_2d_array_face);
            writer.u32(num_cubes);
        }
        SrvDimension::AccelerationStructure { location } => {
            writer.u8(10);
            put_optional_buffer_address(writer, location);
        }
        SrvDimension::BufferByteOffset {
            offset,
            size,
            structure_byte_stride,
            flags,
        } => {
            writer.u8(11);
            writer.u64(offset);
            writer.u64(size);
            writer.u32(structure_byte_stride);
            writer.u32(flags);
        }
    }
}

fn put_srv_mip(
    writer: &mut Writer,
    most_detailed_mip: u32,
    mip_levels: u32,
    resource_min_lod_clamp: f32,
) {
    writer.u32(most_detailed_mip);
    writer.u32(mip_levels);
    writer.f32(resource_min_lod_clamp);
}

fn get_srv_mip(reader: &mut Reader<'_>) -> Result<(u32, u32, f32)> {
    Ok((reader.u32()?, reader.u32()?, reader.f32()?))
}

fn get_srv(reader: &mut Reader<'_>) -> Result<SrvDesc> {
    let format = reader.u32()?;
    let component_mapping = reader.u32()?;
    let dimension = match reader.u8()? {
        0 => SrvDimension::Buffer {
            first_element: reader.u64()?,
            num_elements: reader.u32()?,
            structure_byte_stride: reader.u32()?,
            flags: reader.u32()?,
        },
        1 => {
            let (most_detailed_mip, mip_levels, resource_min_lod_clamp) = get_srv_mip(reader)?;
            SrvDimension::Texture1D {
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            }
        }
        2 => {
            let (most_detailed_mip, mip_levels, resource_min_lod_clamp) = get_srv_mip(reader)?;
            SrvDimension::Texture1DArray {
                most_detailed_mip,
                mip_levels,
                first_array_slice: reader.u32()?,
                array_size: reader.u32()?,
                resource_min_lod_clamp,
            }
        }
        3 => {
            let (most_detailed_mip, mip_levels, resource_min_lod_clamp) = get_srv_mip(reader)?;
            SrvDimension::Texture2D {
                most_detailed_mip,
                mip_levels,
                plane_slice: reader.u32()?,
                resource_min_lod_clamp,
            }
        }
        4 => {
            let (most_detailed_mip, mip_levels, resource_min_lod_clamp) = get_srv_mip(reader)?;
            SrvDimension::Texture2DArray {
                most_detailed_mip,
                mip_levels,
                first_array_slice: reader.u32()?,
                array_size: reader.u32()?,
                plane_slice: reader.u32()?,
                resource_min_lod_clamp,
            }
        }
        5 => SrvDimension::Texture2DMs,
        6 => SrvDimension::Texture2DMsArray {
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        7 => {
            let (most_detailed_mip, mip_levels, resource_min_lod_clamp) = get_srv_mip(reader)?;
            SrvDimension::Texture3D {
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            }
        }
        8 => {
            let (most_detailed_mip, mip_levels, resource_min_lod_clamp) = get_srv_mip(reader)?;
            SrvDimension::TextureCube {
                most_detailed_mip,
                mip_levels,
                resource_min_lod_clamp,
            }
        }
        9 => {
            let (most_detailed_mip, mip_levels, resource_min_lod_clamp) = get_srv_mip(reader)?;
            SrvDimension::TextureCubeArray {
                most_detailed_mip,
                mip_levels,
                first_2d_array_face: reader.u32()?,
                num_cubes: reader.u32()?,
                resource_min_lod_clamp,
            }
        }
        10 => SrvDimension::AccelerationStructure {
            location: get_optional_buffer_address(reader)?,
        },
        11 => SrvDimension::BufferByteOffset {
            offset: reader.u64()?,
            size: reader.u64()?,
            structure_byte_stride: reader.u32()?,
            flags: reader.u32()?,
        },
        value => {
            return Err(Error::UnknownTag {
                kind: "direct3d srv dimension",
                value: u32::from(value),
            });
        }
    };
    Ok(SrvDesc {
        format,
        component_mapping,
        dimension,
    })
}

fn put_optional_uav(writer: &mut Writer, value: Option<UavDesc>) {
    match value {
        Some(desc) => {
            writer.bool(true);
            put_uav(writer, desc);
        }
        None => writer.bool(false),
    }
}

fn get_optional_uav(reader: &mut Reader<'_>) -> Result<Option<UavDesc>> {
    Ok(if reader.bool()? {
        Some(get_uav(reader)?)
    } else {
        None
    })
}

fn put_uav(writer: &mut Writer, desc: UavDesc) {
    writer.u32(desc.format);
    match desc.dimension {
        UavDimension::Buffer {
            first_element,
            num_elements,
            structure_byte_stride,
            counter_offset,
            flags,
        } => {
            writer.u8(0);
            writer.u64(first_element);
            writer.u32(num_elements);
            writer.u32(structure_byte_stride);
            writer.u64(counter_offset);
            writer.u32(flags);
        }
        UavDimension::Texture1D { mip_slice } => {
            writer.u8(1);
            writer.u32(mip_slice);
        }
        UavDimension::Texture1DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => {
            writer.u8(2);
            writer.u32(mip_slice);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        UavDimension::Texture2D {
            mip_slice,
            plane_slice,
        } => {
            writer.u8(3);
            writer.u32(mip_slice);
            writer.u32(plane_slice);
        }
        UavDimension::Texture2DArray {
            mip_slice,
            first_array_slice,
            array_size,
            plane_slice,
        } => {
            writer.u8(4);
            writer.u32(mip_slice);
            writer.u32(first_array_slice);
            writer.u32(array_size);
            writer.u32(plane_slice);
        }
        UavDimension::Texture2DMs => writer.u8(5),
        UavDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => {
            writer.u8(6);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        UavDimension::Texture3D {
            mip_slice,
            first_w_slice,
            w_size,
        } => {
            writer.u8(7);
            writer.u32(mip_slice);
            writer.u32(first_w_slice);
            writer.u32(w_size);
        }
        UavDimension::BufferByteOffset {
            offset,
            size,
            structure_byte_stride,
            counter_offset,
            flags,
        } => {
            writer.u8(8);
            writer.u64(offset);
            writer.u64(size);
            writer.u32(structure_byte_stride);
            writer.u64(counter_offset);
            writer.u32(flags);
        }
    }
}

fn get_uav(reader: &mut Reader<'_>) -> Result<UavDesc> {
    let format = reader.u32()?;
    let dimension = match reader.u8()? {
        0 => UavDimension::Buffer {
            first_element: reader.u64()?,
            num_elements: reader.u32()?,
            structure_byte_stride: reader.u32()?,
            counter_offset: reader.u64()?,
            flags: reader.u32()?,
        },
        1 => UavDimension::Texture1D {
            mip_slice: reader.u32()?,
        },
        2 => UavDimension::Texture1DArray {
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        3 => UavDimension::Texture2D {
            mip_slice: reader.u32()?,
            plane_slice: reader.u32()?,
        },
        4 => UavDimension::Texture2DArray {
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
            plane_slice: reader.u32()?,
        },
        5 => UavDimension::Texture2DMs,
        6 => UavDimension::Texture2DMsArray {
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        7 => UavDimension::Texture3D {
            mip_slice: reader.u32()?,
            first_w_slice: reader.u32()?,
            w_size: reader.u32()?,
        },
        8 => UavDimension::BufferByteOffset {
            offset: reader.u64()?,
            size: reader.u64()?,
            structure_byte_stride: reader.u32()?,
            counter_offset: reader.u64()?,
            flags: reader.u32()?,
        },
        value => {
            return Err(Error::UnknownTag {
                kind: "direct3d uav dimension",
                value: u32::from(value),
            });
        }
    };
    Ok(UavDesc { format, dimension })
}

fn put_optional_rtv(writer: &mut Writer, value: Option<RtvDesc>) {
    match value {
        Some(desc) => {
            writer.bool(true);
            put_rtv(writer, desc);
        }
        None => writer.bool(false),
    }
}

fn get_optional_rtv(reader: &mut Reader<'_>) -> Result<Option<RtvDesc>> {
    Ok(if reader.bool()? {
        Some(get_rtv(reader)?)
    } else {
        None
    })
}

fn put_rtv(writer: &mut Writer, desc: RtvDesc) {
    writer.u32(desc.format);
    match desc.dimension {
        RtvDimension::Buffer {
            first_element,
            num_elements,
        } => {
            writer.u8(0);
            writer.u64(first_element);
            writer.u32(num_elements);
        }
        RtvDimension::Texture1D { mip_slice } => {
            writer.u8(1);
            writer.u32(mip_slice);
        }
        RtvDimension::Texture1DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => {
            writer.u8(2);
            writer.u32(mip_slice);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        RtvDimension::Texture2D {
            mip_slice,
            plane_slice,
        } => {
            writer.u8(3);
            writer.u32(mip_slice);
            writer.u32(plane_slice);
        }
        RtvDimension::Texture2DArray {
            mip_slice,
            first_array_slice,
            array_size,
            plane_slice,
        } => {
            writer.u8(4);
            writer.u32(mip_slice);
            writer.u32(first_array_slice);
            writer.u32(array_size);
            writer.u32(plane_slice);
        }
        RtvDimension::Texture2DMs => writer.u8(5),
        RtvDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => {
            writer.u8(6);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        RtvDimension::Texture3D {
            mip_slice,
            first_w_slice,
            w_size,
        } => {
            writer.u8(7);
            writer.u32(mip_slice);
            writer.u32(first_w_slice);
            writer.u32(w_size);
        }
    }
}

fn get_rtv(reader: &mut Reader<'_>) -> Result<RtvDesc> {
    let format = reader.u32()?;
    let dimension = match reader.u8()? {
        0 => RtvDimension::Buffer {
            first_element: reader.u64()?,
            num_elements: reader.u32()?,
        },
        1 => RtvDimension::Texture1D {
            mip_slice: reader.u32()?,
        },
        2 => RtvDimension::Texture1DArray {
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        3 => RtvDimension::Texture2D {
            mip_slice: reader.u32()?,
            plane_slice: reader.u32()?,
        },
        4 => RtvDimension::Texture2DArray {
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
            plane_slice: reader.u32()?,
        },
        5 => RtvDimension::Texture2DMs,
        6 => RtvDimension::Texture2DMsArray {
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        7 => RtvDimension::Texture3D {
            mip_slice: reader.u32()?,
            first_w_slice: reader.u32()?,
            w_size: reader.u32()?,
        },
        value => {
            return Err(Error::UnknownTag {
                kind: "direct3d rtv dimension",
                value: u32::from(value),
            });
        }
    };
    Ok(RtvDesc { format, dimension })
}

fn put_optional_dsv(writer: &mut Writer, value: Option<DsvDesc>) {
    match value {
        Some(desc) => {
            writer.bool(true);
            put_dsv(writer, desc);
        }
        None => writer.bool(false),
    }
}

fn get_optional_dsv(reader: &mut Reader<'_>) -> Result<Option<DsvDesc>> {
    Ok(if reader.bool()? {
        Some(get_dsv(reader)?)
    } else {
        None
    })
}

fn put_dsv(writer: &mut Writer, desc: DsvDesc) {
    writer.u32(desc.format);
    writer.u32(desc.flags);
    match desc.dimension {
        DsvDimension::Texture1D { mip_slice } => {
            writer.u8(0);
            writer.u32(mip_slice);
        }
        DsvDimension::Texture1DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => {
            writer.u8(1);
            writer.u32(mip_slice);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        DsvDimension::Texture2D { mip_slice } => {
            writer.u8(2);
            writer.u32(mip_slice);
        }
        DsvDimension::Texture2DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => {
            writer.u8(3);
            writer.u32(mip_slice);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
        DsvDimension::Texture2DMs => writer.u8(4),
        DsvDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => {
            writer.u8(5);
            writer.u32(first_array_slice);
            writer.u32(array_size);
        }
    }
}

fn get_dsv(reader: &mut Reader<'_>) -> Result<DsvDesc> {
    let format = reader.u32()?;
    let flags = reader.u32()?;
    let dimension = match reader.u8()? {
        0 => DsvDimension::Texture1D {
            mip_slice: reader.u32()?,
        },
        1 => DsvDimension::Texture1DArray {
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        2 => DsvDimension::Texture2D {
            mip_slice: reader.u32()?,
        },
        3 => DsvDimension::Texture2DArray {
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        4 => DsvDimension::Texture2DMs,
        5 => DsvDimension::Texture2DMsArray {
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
        },
        value => {
            return Err(Error::UnknownTag {
                kind: "direct3d dsv dimension",
                value: u32::from(value),
            });
        }
    };
    Ok(DsvDesc {
        format,
        flags,
        dimension,
    })
}

impl DescriptorRef {
    pub(crate) fn encode_ref(self, writer: &mut Writer) {
        self.encode(writer);
    }

    pub(crate) fn decode_ref(reader: &mut Reader<'_>) -> Result<Self> {
        Self::decode(reader)
    }
}
