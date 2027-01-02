use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_bytes, get_vec, put_bytes, put_vec};
use crate::error::Result;
use crate::vulkan::command::{SubresourceLayers, SubresourceRange};
use crate::vulkan::{Sampler, SamplerCustomBorderColor};

#[derive(Clone, Copy, Debug)]
pub struct LayoutTransition {
    pub image: ObjectId,
    pub old_layout: u32,
    pub new_layout: u32,
    pub range: SubresourceRange,
}

impl LayoutTransition {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.image.raw());
        writer.u32(self.old_layout);
        writer.u32(self.new_layout);
        writer.u32(self.range.aspect);
        writer.u32(self.range.base_mip_level);
        writer.u32(self.range.level_count);
        writer.u32(self.range.base_array_layer);
        writer.u32(self.range.layer_count);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            image: crate::vulkan::command::read_object(reader)?,
            old_layout: reader.u32()?,
            new_layout: reader.u32()?,
            range: SubresourceRange {
                aspect: reader.u32()?,
                base_mip_level: reader.u32()?,
                level_count: reader.u32()?,
                base_array_layer: reader.u32()?,
                layer_count: reader.u32()?,
            },
        })
    }
}

#[derive(Clone, Debug)]
pub struct ImageWrite {
    pub image: ObjectId,
    pub layout: u32,
    pub row_length: u32,
    pub image_height: u32,
    pub subresource: SubresourceLayers,
    pub offset: [i32; 3],
    pub extent: [u32; 3],
    pub data: Vec<u8>,
}

impl ImageWrite {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.image.raw());
        writer.u32(self.layout);
        writer.u32(self.row_length);
        writer.u32(self.image_height);
        encode_layers(writer, &self.subresource);
        writer.i32(self.offset[0]);
        writer.i32(self.offset[1]);
        writer.i32(self.offset[2]);
        writer.u32(self.extent[0]);
        writer.u32(self.extent[1]);
        writer.u32(self.extent[2]);
        put_bytes(writer, &self.data)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            image: crate::vulkan::command::read_object(reader)?,
            layout: reader.u32()?,
            row_length: reader.u32()?,
            image_height: reader.u32()?,
            subresource: decode_layers(reader)?,
            offset: [reader.i32()?, reader.i32()?, reader.i32()?],
            extent: [reader.u32()?, reader.u32()?, reader.u32()?],
            data: get_bytes(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ImageCopyRegion {
    pub source: ObjectId,
    pub destination: ObjectId,
    pub source_layout: u32,
    pub destination_layout: u32,
    pub source_subresource: SubresourceLayers,
    pub source_offset: [i32; 3],
    pub destination_subresource: SubresourceLayers,
    pub destination_offset: [i32; 3],
    pub extent: [u32; 3],
}

impl ImageCopyRegion {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.source.raw());
        writer.u32(self.destination.raw());
        writer.u32(self.source_layout);
        writer.u32(self.destination_layout);
        encode_layers(writer, &self.source_subresource);
        writer.i32(self.source_offset[0]);
        writer.i32(self.source_offset[1]);
        writer.i32(self.source_offset[2]);
        encode_layers(writer, &self.destination_subresource);
        writer.i32(self.destination_offset[0]);
        writer.i32(self.destination_offset[1]);
        writer.i32(self.destination_offset[2]);
        writer.u32(self.extent[0]);
        writer.u32(self.extent[1]);
        writer.u32(self.extent[2]);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            source: crate::vulkan::command::read_object(reader)?,
            destination: crate::vulkan::command::read_object(reader)?,
            source_layout: reader.u32()?,
            destination_layout: reader.u32()?,
            source_subresource: decode_layers(reader)?,
            source_offset: [reader.i32()?, reader.i32()?, reader.i32()?],
            destination_subresource: decode_layers(reader)?,
            destination_offset: [reader.i32()?, reader.i32()?, reader.i32()?],
            extent: [reader.u32()?, reader.u32()?, reader.u32()?],
        })
    }
}

fn encode_layers(writer: &mut Writer, layers: &SubresourceLayers) {
    writer.u32(layers.aspect);
    writer.u32(layers.mip_level);
    writer.u32(layers.base_array_layer);
    writer.u32(layers.layer_count);
}

fn decode_layers(reader: &mut Reader<'_>) -> Result<SubresourceLayers> {
    Ok(SubresourceLayers {
        aspect: reader.u32()?,
        mip_level: reader.u32()?,
        base_array_layer: reader.u32()?,
        layer_count: reader.u32()?,
    })
}

#[derive(Clone, Debug)]
pub enum HostImageOp {
    Transition(Vec<LayoutTransition>),
    Upload(Vec<ImageWrite>),
    Download(Vec<DownloadRange>),
    Copy(Vec<ImageCopyRegion>),
}

#[derive(Clone, Copy, Debug)]
pub struct DownloadRange {
    pub image: ObjectId,
    pub layout: u32,
    pub subresource: SubresourceLayers,
    pub offset: [i32; 3],
    pub extent: [u32; 3],
}

impl DownloadRange {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.image.raw());
        writer.u32(self.layout);
        encode_layers(writer, &self.subresource);
        writer.i32(self.offset[0]);
        writer.i32(self.offset[1]);
        writer.i32(self.offset[2]);
        writer.u32(self.extent[0]);
        writer.u32(self.extent[1]);
        writer.u32(self.extent[2]);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            image: crate::vulkan::command::read_object(reader)?,
            layout: reader.u32()?,
            subresource: decode_layers(reader)?,
            offset: [reader.i32()?, reader.i32()?, reader.i32()?],
            extent: [reader.u32()?, reader.u32()?, reader.u32()?],
        })
    }
}

#[derive(Clone, Debug)]
pub struct HostImageEvent {
    pub sequence: u64,
    pub frame_index: u32,
    pub op: HostImageOp,
}

impl HostImageEvent {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.frame_index);
        match &self.op {
            HostImageOp::Transition(transitions) => {
                writer.u8(0);
                put_vec(writer, transitions, |writer, transition| {
                    transition.encode(writer)
                })?;
            }
            HostImageOp::Upload(writes) => {
                writer.u8(1);
                put_vec(writer, writes, |writer, write| write.encode(writer))?;
            }
            HostImageOp::Copy(regions) => {
                writer.u8(2);
                put_vec(writer, regions, |writer, region| region.encode(writer))?;
            }
            HostImageOp::Download(ranges) => {
                writer.u8(3);
                put_vec(writer, ranges, |writer, range| range.encode(writer))?;
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let sequence = reader.u64()?;
        let frame_index = reader.u32()?;
        let op = match reader.u8()? {
            0 => HostImageOp::Transition(get_vec(reader, LayoutTransition::decode)?),
            1 => HostImageOp::Upload(get_vec(reader, ImageWrite::decode)?),
            2 => HostImageOp::Copy(get_vec(reader, ImageCopyRegion::decode)?),
            3 => HostImageOp::Download(get_vec(reader, DownloadRange::decode)?),
            value => {
                return Err(crate::Error::UnknownTag {
                    kind: "host image operation",
                    value: u32::from(value),
                });
            }
        };
        Ok(Self {
            sequence,
            frame_index,
            op,
        })
    }

    pub fn images(&self) -> Vec<ObjectId> {
        match &self.op {
            HostImageOp::Transition(transitions) => transitions
                .iter()
                .map(|transition| transition.image)
                .collect(),
            HostImageOp::Upload(writes) => writes.iter().map(|write| write.image).collect(),
            HostImageOp::Download(ranges) => ranges.iter().map(|range| range.image).collect(),
            HostImageOp::Copy(regions) => regions
                .iter()
                .flat_map(|region| [region.source, region.destination])
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct HostWrite {
    pub sequence: u64,
    pub frame_index: u32,
    pub resource: ObjectId,
    pub offset: u64,
    pub memory: ObjectId,
    pub memory_offset: u64,
    pub data: Vec<u8>,
}

impl HostWrite {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.frame_index);
        writer.u32(self.resource.raw());
        writer.u64(self.offset);
        writer.u32(self.memory.raw());
        writer.u64(self.memory_offset);
        put_bytes(writer, &self.data)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            frame_index: reader.u32()?,
            resource: crate::vulkan::command::read_object(reader)?,
            offset: reader.u64()?,
            memory: crate::vulkan::command::read_object(reader)?,
            memory_offset: reader.u64()?,
            data: get_bytes(reader)?,
        })
    }
}

#[derive(Clone, Debug)]
pub enum ResourceDescriptor {
    Buffer {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        descriptor_type: u32,
        format: u32,
    },
    Image {
        image: ObjectId,
        descriptor_type: u32,
        flags: u32,
        view_type: u32,
        format: u32,
        components: [i32; 4],
        subresource: SubresourceRange,
        usage: u32,
        min_lod: Option<u32>,
        slice: Option<(u32, u32)>,
        ycbcr_conversion: Option<ObjectId>,
        astc_decode: Option<u32>,
        sample_weight: Option<(i32, i32, u32, u32, u32)>,
        layout: u32,
    },
    AccelerationStructure {
        structure: ObjectId,
        descriptor_type: u32,
        size: u64,
    },
    AccelerationStructureNv {
        structure: ObjectId,
        descriptor_type: u32,
        size: u64,
    },
    Tensor {
        tensor: ObjectId,
        descriptor_type: u32,
        flags: u64,
        format: u32,
    },
}

impl ResourceDescriptor {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Buffer {
                buffer,
                offset,
                size,
                descriptor_type,
                format,
            } => {
                writer.u8(0);
                writer.u32(buffer.raw());
                writer.u64(*offset);
                writer.u64(*size);
                writer.u32(*descriptor_type);
                writer.u32(*format);
            }
            Self::Image {
                image,
                descriptor_type,
                flags,
                view_type,
                format,
                components,
                subresource,
                usage,
                min_lod,
                slice,
                ycbcr_conversion,
                astc_decode,
                sample_weight,
                layout,
            } => {
                writer.u8(1);
                writer.u32(image.raw());
                writer.u32(*descriptor_type);
                writer.u32(*flags);
                writer.u32(*view_type);
                writer.u32(*format);
                for component in components {
                    writer.u32(*component as u32);
                }
                writer.u32(subresource.aspect);
                writer.u32(subresource.base_mip_level);
                writer.u32(subresource.level_count);
                writer.u32(subresource.base_array_layer);
                writer.u32(subresource.layer_count);
                writer.u32(*usage);
                writer.bool(min_lod.is_some());
                if let Some(min_lod) = min_lod {
                    writer.u32(*min_lod);
                }
                writer.bool(slice.is_some());
                if let Some((offset, count)) = slice {
                    writer.u32(*offset);
                    writer.u32(*count);
                }
                writer.bool(ycbcr_conversion.is_some());
                if let Some(conversion) = ycbcr_conversion {
                    writer.u32(conversion.raw());
                }
                writer.bool(astc_decode.is_some());
                if let Some(mode) = astc_decode {
                    writer.u32(*mode);
                }
                writer.bool(sample_weight.is_some());
                if let Some((x, y, width, height, phases)) = sample_weight {
                    writer.u32(*x as u32);
                    writer.u32(*y as u32);
                    writer.u32(*width);
                    writer.u32(*height);
                    writer.u32(*phases);
                }
                writer.u32(*layout);
            }
            Self::AccelerationStructure {
                structure,
                descriptor_type,
                size,
            } => {
                writer.u8(2);
                writer.u32(structure.raw());
                writer.u32(*descriptor_type);
                writer.u64(*size);
            }
            Self::AccelerationStructureNv {
                structure,
                descriptor_type,
                size,
            } => {
                writer.u8(4);
                writer.u32(structure.raw());
                writer.u32(*descriptor_type);
                writer.u64(*size);
            }
            Self::Tensor {
                tensor,
                descriptor_type,
                flags,
                format,
            } => {
                writer.u8(3);
                writer.u32(tensor.raw());
                writer.u32(*descriptor_type);
                writer.u64(*flags);
                writer.u32(*format);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Buffer {
                buffer: crate::vulkan::command::read_object(reader)?,
                offset: reader.u64()?,
                size: reader.u64()?,
                descriptor_type: reader.u32()?,
                format: reader.u32()?,
            }),
            1 => Ok(Self::Image {
                image: crate::vulkan::command::read_object(reader)?,
                descriptor_type: reader.u32()?,
                flags: reader.u32()?,
                view_type: reader.u32()?,
                format: reader.u32()?,
                components: [
                    reader.u32()? as i32,
                    reader.u32()? as i32,
                    reader.u32()? as i32,
                    reader.u32()? as i32,
                ],
                subresource: SubresourceRange {
                    aspect: reader.u32()?,
                    base_mip_level: reader.u32()?,
                    level_count: reader.u32()?,
                    base_array_layer: reader.u32()?,
                    layer_count: reader.u32()?,
                },
                usage: reader.u32()?,
                min_lod: reader.bool()?.then(|| reader.u32()).transpose()?,
                slice: {
                    if reader.bool()? {
                        Some((reader.u32()?, reader.u32()?))
                    } else {
                        None
                    }
                },
                ycbcr_conversion: if reader.bool()? {
                    Some(crate::vulkan::command::read_object(reader)?)
                } else {
                    None
                },
                astc_decode: if reader.bool()? {
                    Some(reader.u32()?)
                } else {
                    None
                },
                sample_weight: if reader.bool()? {
                    Some((
                        reader.u32()? as i32,
                        reader.u32()? as i32,
                        reader.u32()?,
                        reader.u32()?,
                        reader.u32()?,
                    ))
                } else {
                    None
                },
                layout: reader.u32()?,
            }),
            2 => Ok(Self::AccelerationStructure {
                structure: crate::vulkan::command::read_object(reader)?,
                descriptor_type: reader.u32()?,
                size: reader.u64()?,
            }),
            3 => Ok(Self::Tensor {
                tensor: crate::vulkan::command::read_object(reader)?,
                descriptor_type: reader.u32()?,
                flags: reader.u64()?,
                format: reader.u32()?,
            }),
            4 => Ok(Self::AccelerationStructureNv {
                structure: crate::vulkan::command::read_object(reader)?,
                descriptor_type: reader.u32()?,
                size: reader.u64()?,
            }),
            value => Err(crate::error::Error::UnknownTag {
                kind: "resource descriptor",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug)]
pub struct HostDescriptorRange {
    pub memory: ObjectId,
    pub offset: u64,
    pub size: u64,
}

impl HostDescriptorRange {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.memory.raw());
        writer.u64(self.offset);
        writer.u64(self.size);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            memory: crate::vulkan::command::read_object(reader)?,
            offset: reader.u64()?,
            size: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomBorderColorOp {
    Register {
        index: u32,
        color: SamplerCustomBorderColor,
    },
    Unregister {
        index: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomBorderColorEvent {
    pub sequence: u64,
    pub frame_index: u32,
    pub device: u32,
    pub op: CustomBorderColorOp,
}

impl CustomBorderColorEvent {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.frame_index);
        writer.u32(self.device);
        match &self.op {
            CustomBorderColorOp::Register { index, color } => {
                writer.u8(0);
                writer.u32(*index);
                color.encode(writer)?;
            }
            CustomBorderColorOp::Unregister { index } => {
                writer.u8(1);
                writer.u32(*index);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let sequence = reader.u64()?;
        let frame_index = reader.u32()?;
        let device = reader.u32()?;
        let op = match reader.u8()? {
            0 => CustomBorderColorOp::Register {
                index: reader.u32()?,
                color: SamplerCustomBorderColor::decode(reader)?,
            },
            1 => CustomBorderColorOp::Unregister {
                index: reader.u32()?,
            },
            value => {
                return Err(crate::error::Error::UnknownTag {
                    kind: "custom border color op",
                    value: u32::from(value),
                });
            }
        };
        Ok(Self {
            sequence,
            frame_index,
            device,
            op,
        })
    }
}

#[derive(Clone, Debug)]
pub struct HostDescriptorWrite {
    pub sequence: u64,
    pub frame_index: u32,
    pub resources: Vec<ResourceDescriptor>,
    pub samplers: Vec<Sampler>,
    pub ranges: Vec<HostDescriptorRange>,
}

impl HostDescriptorWrite {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.frame_index);
        put_vec(writer, &self.resources, |writer, resource| {
            resource.encode(writer)
        })?;
        put_vec(writer, &self.samplers, |writer, sampler| {
            sampler.encode_embedded(writer)
        })?;
        put_vec(writer, &self.ranges, |writer, range| range.encode(writer))?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            frame_index: reader.u32()?,
            resources: get_vec(reader, ResourceDescriptor::decode)?,
            samplers: get_vec(reader, Sampler::decode_embedded)?,
            ranges: get_vec(reader, HostDescriptorRange::decode)?,
        })
    }
}
