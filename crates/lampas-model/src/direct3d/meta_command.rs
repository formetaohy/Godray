use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use super::address::BufferAddress;
use super::descriptor::DescriptorRef;
use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetaCommandParameter {
    pub name: String,
    pub parameter_type: u32,
    pub flags: u32,
    pub required_resource_state: u32,
    pub structure_offset: u32,
}

impl MetaCommandParameter {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.parameter_type);
        writer.u32(self.flags);
        writer.u32(self.required_resource_state);
        writer.u32(self.structure_offset);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            parameter_type: reader.u32()?,
            flags: reader.u32()?,
            required_resource_state: reader.u32()?,
            structure_offset: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetaCommandStage {
    pub stage: u32,
    pub structure_size: u32,
    pub parameters: Vec<MetaCommandParameter>,
}

impl MetaCommandStage {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.stage);
        writer.u32(self.structure_size);
        writer.count(self.parameters.len())?;
        for parameter in &self.parameters {
            parameter.encode(writer)?;
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let stage = reader.u32()?;
        let structure_size = reader.u32()?;
        let count = reader.count()?;
        let mut parameters = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            parameters.push(MetaCommandParameter::decode(reader)?);
        }
        Ok(Self {
            stage,
            structure_size,
            parameters,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MetaCommandReference {
    BufferAddress {
        offset: u32,
        address: BufferAddress,
    },
    CpuDescriptor {
        offset: u32,
        descriptor: DescriptorRef,
    },
    GpuDescriptor {
        offset: u32,
        descriptor: DescriptorRef,
    },
}

impl MetaCommandReference {
    pub fn offset(&self) -> u32 {
        match self {
            Self::BufferAddress { offset, .. }
            | Self::CpuDescriptor { offset, .. }
            | Self::GpuDescriptor { offset, .. } => *offset,
        }
    }

    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::BufferAddress { offset, address } => {
                writer.u8(0);
                writer.u32(*offset);
                writer.u32(address.resource.raw());
                writer.u64(address.offset);
            }
            Self::CpuDescriptor { offset, descriptor } => {
                writer.u8(1);
                writer.u32(*offset);
                writer.u32(descriptor.heap.raw());
                writer.u32(descriptor.index);
            }
            Self::GpuDescriptor { offset, descriptor } => {
                writer.u8(2);
                writer.u32(*offset);
                writer.u32(descriptor.heap.raw());
                writer.u32(descriptor.index);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::BufferAddress {
                offset: reader.u32()?,
                address: BufferAddress {
                    resource: ObjectId::from_raw(reader.u32()?),
                    offset: reader.u64()?,
                },
            }),
            1 => Ok(Self::CpuDescriptor {
                offset: reader.u32()?,
                descriptor: DescriptorRef {
                    heap: ObjectId::from_raw(reader.u32()?),
                    index: reader.u32()?,
                },
            }),
            2 => Ok(Self::GpuDescriptor {
                offset: reader.u32()?,
                descriptor: DescriptorRef {
                    heap: ObjectId::from_raw(reader.u32()?),
                    index: reader.u32()?,
                },
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d meta command reference",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetaCommandPayload {
    pub data: Vec<u8>,
    pub references: Vec<MetaCommandReference>,
}

impl MetaCommandPayload {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        writer.count(self.references.len())?;
        for reference in &self.references {
            reference.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let data = reader.bytes()?;
        let count = reader.count()?;
        let mut references = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            references.push(MetaCommandReference::decode(reader)?);
        }
        Ok(Self { data, references })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetaCommand {
    pub command_id: [u8; 16],
    pub node_mask: u32,
    pub initial_dirty_state: u32,
    pub execution_dirty_state: u32,
    pub stages: Vec<MetaCommandStage>,
    pub creation: MetaCommandPayload,
}

impl MetaCommand {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.command_id.len())?;
        writer.bytes(&self.command_id);
        writer.u32(self.node_mask);
        writer.u32(self.initial_dirty_state);
        writer.u32(self.execution_dirty_state);
        writer.count(self.stages.len())?;
        for stage in &self.stages {
            stage.encode(writer)?;
        }
        self.creation.encode(writer)
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let id = reader.bytes()?;
        let command_id: [u8; 16] = id.try_into().map_err(|_| Error::UnknownTag {
            kind: "direct3d meta command id length",
            value: 0,
        })?;
        let node_mask = reader.u32()?;
        let initial_dirty_state = reader.u32()?;
        let execution_dirty_state = reader.u32()?;
        let count = reader.count()?;
        let mut stages = Vec::with_capacity(count.min(8));
        for _ in 0..count {
            stages.push(MetaCommandStage::decode(reader)?);
        }
        let creation = MetaCommandPayload::decode(reader)?;
        Ok(Self {
            command_id,
            node_mask,
            initial_dirty_state,
            execution_dirty_state,
            stages,
            creation,
        })
    }
}
