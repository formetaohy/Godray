use lampas_core::binary::{Reader, Writer};

use super::address::{
    BufferAddress, BufferRange, BufferRangeStride, get_optional_buffer_range,
    get_optional_buffer_range_stride, put_optional_buffer_range, put_optional_buffer_range_stride,
};
use super::descriptor::DescriptorRef;
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramIdentifier {
    pub opaque_data: [u64; 4],
}

impl ProgramIdentifier {
    pub fn encode(self, writer: &mut Writer) {
        for value in self.opaque_data {
            writer.u64(value);
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            opaque_data: [reader.u64()?, reader.u64()?, reader.u64()?, reader.u64()?],
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetProgram {
    GenericPipeline {
        program_identifier: ProgramIdentifier,
    },
    RaytracingPipeline {
        program_identifier: ProgramIdentifier,
    },
    WorkGraph {
        program_identifier: ProgramIdentifier,
        flags: u32,
        backing_memory: Option<BufferRange>,
        node_local_root_arguments_table: Option<BufferRangeStride>,
    },
    MlirProgram {
        program_identifier: ProgramIdentifier,
        flags: u32,
    },
}

impl SetProgram {
    pub fn encode(&self, writer: &mut Writer) {
        match self {
            Self::GenericPipeline { program_identifier } => {
                writer.u8(0);
                program_identifier.encode(writer);
            }
            Self::RaytracingPipeline { program_identifier } => {
                writer.u8(1);
                program_identifier.encode(writer);
            }
            Self::WorkGraph {
                program_identifier,
                flags,
                backing_memory,
                node_local_root_arguments_table,
            } => {
                writer.u8(2);
                program_identifier.encode(writer);
                writer.u32(*flags);
                put_optional_buffer_range(writer, *backing_memory);
                put_optional_buffer_range_stride(writer, *node_local_root_arguments_table);
            }
            Self::MlirProgram {
                program_identifier,
                flags,
            } => {
                writer.u8(3);
                program_identifier.encode(writer);
                writer.u32(*flags);
            }
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::GenericPipeline {
                program_identifier: ProgramIdentifier::decode(reader)?,
            }),
            1 => Ok(Self::RaytracingPipeline {
                program_identifier: ProgramIdentifier::decode(reader)?,
            }),
            2 => Ok(Self::WorkGraph {
                program_identifier: ProgramIdentifier::decode(reader)?,
                flags: reader.u32()?,
                backing_memory: get_optional_buffer_range(reader)?,
                node_local_root_arguments_table: get_optional_buffer_range_stride(reader)?,
            }),
            3 => Ok(Self::MlirProgram {
                program_identifier: ProgramIdentifier::decode(reader)?,
                flags: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d set program kind",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeCpuInput {
    pub entrypoint_index: u32,
    pub num_records: u32,
    pub record_stride: u64,
    pub records: Vec<u8>,
}

impl NodeCpuInput {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.entrypoint_index);
        writer.u32(self.num_records);
        writer.u64(self.record_stride);
        writer.count(self.records.len())?;
        writer.bytes(&self.records);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            entrypoint_index: reader.u32()?,
            num_records: reader.u32()?,
            record_stride: reader.u64()?,
            records: reader.bytes()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MlirProgramBindingValue {
    GpuVirtualAddress(BufferRange),
    GpuDescriptor(DescriptorRef),
    Cpu(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MlirProgramBinding {
    pub bind_point_index: u32,
    pub flags: u32,
    pub value: MlirProgramBindingValue,
}

impl MlirProgramBinding {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.bind_point_index);
        writer.u32(self.flags);
        match &self.value {
            MlirProgramBindingValue::GpuVirtualAddress(range) => {
                writer.u8(0);
                range.encode(writer);
            }
            MlirProgramBindingValue::GpuDescriptor(reference) => {
                writer.u8(1);
                writer.u32(reference.heap.raw());
                writer.u32(reference.index);
            }
            MlirProgramBindingValue::Cpu(data) => {
                writer.u8(2);
                writer.count(data.len())?;
                writer.bytes(data);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let bind_point_index = reader.u32()?;
        let flags = reader.u32()?;
        let value = match reader.u8()? {
            0 => MlirProgramBindingValue::GpuVirtualAddress(BufferRange::decode(reader)?),
            1 => MlirProgramBindingValue::GpuDescriptor(DescriptorRef {
                heap: lampas_core::ObjectId::from_raw(reader.u32()?),
                index: reader.u32()?,
            }),
            2 => MlirProgramBindingValue::Cpu(reader.bytes()?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "direct3d mlir program binding",
                    value: u32::from(value),
                });
            }
        };
        Ok(Self {
            bind_point_index,
            flags,
            value,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DispatchGraphInput {
    NodeCpu(NodeCpuInput),
    NodeGpu(BufferAddress),
    MultiNodeCpu(Vec<NodeCpuInput>),
    MultiNodeGpu(BufferAddress),
    MlirProgram(Vec<MlirProgramBinding>),
}

impl DispatchGraphInput {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::NodeCpu(input) => {
                writer.u8(0);
                input.encode(writer)?;
            }
            Self::NodeGpu(address) => {
                writer.u8(1);
                address.encode(writer);
            }
            Self::MultiNodeCpu(inputs) => {
                writer.u8(2);
                writer.count(inputs.len())?;
                for input in inputs {
                    input.encode(writer)?;
                }
            }
            Self::MultiNodeGpu(address) => {
                writer.u8(3);
                address.encode(writer);
            }
            Self::MlirProgram(bindings) => {
                writer.u8(4);
                writer.count(bindings.len())?;
                for binding in bindings {
                    binding.encode(writer)?;
                }
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::NodeCpu(NodeCpuInput::decode(reader)?)),
            1 => Ok(Self::NodeGpu(BufferAddress::decode(reader)?)),
            2 => {
                let count = reader.count()?;
                let mut inputs = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    inputs.push(NodeCpuInput::decode(reader)?);
                }
                Ok(Self::MultiNodeCpu(inputs))
            }
            3 => Ok(Self::MultiNodeGpu(BufferAddress::decode(reader)?)),
            4 => {
                let count = reader.count()?;
                let mut bindings = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    bindings.push(MlirProgramBinding::decode(reader)?);
                }
                Ok(Self::MlirProgram(bindings))
            }
            value => Err(Error::UnknownTag {
                kind: "direct3d dispatch graph input",
                value: u32::from(value),
            }),
        }
    }
}
