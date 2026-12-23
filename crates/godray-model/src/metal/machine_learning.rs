use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::Result;

use super::tensor::{get_rank_values, put_rank_values};

pub const BINDING_TYPE_TENSOR: u32 = 37;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TensorInputDimensions {
    pub buffer_index: u32,
    pub dimensions: Vec<u64>,
}

impl TensorInputDimensions {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.buffer_index);
        put_rank_values(writer, &self.dimensions)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer_index: reader.u32()?,
            dimensions: get_rank_values(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineLearningBinding {
    pub name: String,
    pub index: u32,
    pub binding_type: u32,
    pub access: u32,
    pub tensor_data_type: Option<u32>,
    pub dimensions: Option<Vec<u64>>,
}

impl MachineLearningBinding {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.index);
        writer.u32(self.binding_type);
        writer.u32(self.access);
        match self.tensor_data_type {
            Some(data_type) => {
                writer.bool(true);
                writer.u32(data_type);
            }
            None => writer.bool(false),
        }
        match &self.dimensions {
            Some(dimensions) => {
                writer.bool(true);
                put_rank_values(writer, dimensions)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let name = reader.string()?;
        let index = reader.u32()?;
        let binding_type = reader.u32()?;
        let access = reader.u32()?;
        let tensor_data_type = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let dimensions = if reader.bool()? {
            Some(get_rank_values(reader)?)
        } else {
            None
        };
        Ok(Self {
            name,
            index,
            binding_type,
            access,
            tensor_data_type,
            dimensions,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineLearningPipelineDesc {
    pub function: ObjectId,
    pub input_dimensions: Vec<TensorInputDimensions>,
    pub bindings: Vec<MachineLearningBinding>,
    pub intermediates_heap_size: u64,
}

impl MachineLearningPipelineDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.function.raw());
        writer.count(self.input_dimensions.len())?;
        for input in &self.input_dimensions {
            input.encode(writer)?;
        }
        writer.count(self.bindings.len())?;
        for binding in &self.bindings {
            binding.encode(writer)?;
        }
        writer.u64(self.intermediates_heap_size);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let function = ObjectId::from_raw(reader.u32()?);
        let count = reader.count()?;
        let mut input_dimensions = Vec::with_capacity(count.min(1 << 6));
        for _ in 0..count {
            input_dimensions.push(TensorInputDimensions::decode(reader)?);
        }
        let count = reader.count()?;
        let mut bindings = Vec::with_capacity(count.min(1 << 10));
        for _ in 0..count {
            bindings.push(MachineLearningBinding::decode(reader)?);
        }
        let intermediates_heap_size = reader.u64()?;
        Ok(Self {
            function,
            input_dimensions,
            bindings,
            intermediates_heap_size,
        })
    }
}
