use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::Result;

pub const MAX_TENSOR_RANK: usize = 8;
pub const TENSOR_USAGE_COMPUTE: u64 = 1 << 0;
pub const TENSOR_USAGE_RENDER: u64 = 1 << 1;
pub const TENSOR_USAGE_MACHINE_LEARNING: u64 = 1 << 2;
pub const TENSOR_USAGE_ALL: u64 =
    TENSOR_USAGE_COMPUTE | TENSOR_USAGE_RENDER | TENSOR_USAGE_MACHINE_LEARNING;

pub const TENSOR_DATA_TYPE_FLOAT32: u32 = 3;
pub const TENSOR_DATA_TYPE_FLOAT16: u32 = 16;
pub const TENSOR_DATA_TYPE_INT32: u32 = 29;
pub const TENSOR_DATA_TYPE_UINT32: u32 = 33;
pub const TENSOR_DATA_TYPE_INT16: u32 = 37;
pub const TENSOR_DATA_TYPE_UINT16: u32 = 41;
pub const TENSOR_DATA_TYPE_INT8: u32 = 45;
pub const TENSOR_DATA_TYPE_UINT8: u32 = 49;
pub const TENSOR_DATA_TYPE_BFLOAT16: u32 = 121;

pub fn tensor_data_type_size(data_type: u32) -> Option<u64> {
    Some(match data_type {
        TENSOR_DATA_TYPE_FLOAT32 | TENSOR_DATA_TYPE_INT32 | TENSOR_DATA_TYPE_UINT32 => 4,
        TENSOR_DATA_TYPE_FLOAT16
        | TENSOR_DATA_TYPE_BFLOAT16
        | TENSOR_DATA_TYPE_INT16
        | TENSOR_DATA_TYPE_UINT16 => 2,
        TENSOR_DATA_TYPE_INT8 | TENSOR_DATA_TYPE_UINT8 => 1,
        _ => return None,
    })
}

pub fn tensor_data_type_name(data_type: u32) -> &'static str {
    match data_type {
        TENSOR_DATA_TYPE_FLOAT32 => "float32",
        TENSOR_DATA_TYPE_FLOAT16 => "float16",
        TENSOR_DATA_TYPE_INT32 => "int32",
        TENSOR_DATA_TYPE_UINT32 => "uint32",
        TENSOR_DATA_TYPE_INT16 => "int16",
        TENSOR_DATA_TYPE_UINT16 => "uint16",
        TENSOR_DATA_TYPE_INT8 => "int8",
        TENSOR_DATA_TYPE_UINT8 => "uint8",
        TENSOR_DATA_TYPE_BFLOAT16 => "bfloat16",
        _ => "unknown",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TensorBuffer {
    pub buffer: ObjectId,
    pub offset: u64,
}

impl TensorBuffer {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.buffer.raw());
        writer.u64(self.offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TensorDesc {
    pub dimensions: Vec<u64>,
    pub strides: Option<Vec<u64>>,
    pub data_type: u32,
    pub usage: u64,
    pub resource_options: u64,
    pub buffer: Option<TensorBuffer>,
}

pub fn put_rank_values(writer: &mut Writer, values: &[u64]) -> Result<()> {
    writer.count(values.len())?;
    for value in values {
        writer.u64(*value);
    }
    Ok(())
}

pub fn get_rank_values(reader: &mut Reader<'_>) -> Result<Vec<u64>> {
    let count = reader.count()?;
    if count > MAX_TENSOR_RANK {
        return Err(crate::error::Error::OutOfRange {
            kind: "tensor rank",
            value: count as u64,
            limit: MAX_TENSOR_RANK as u64,
        });
    }
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push(reader.u64()?);
    }
    Ok(values)
}

impl TensorDesc {
    pub fn element_size(&self) -> Option<u64> {
        tensor_data_type_size(self.data_type)
    }

    pub fn effective_strides(&self) -> Option<Vec<u64>> {
        let rank = self.dimensions.len();
        if rank > MAX_TENSOR_RANK {
            return None;
        }
        if let Some(strides) = &self.strides {
            return (strides.len() == rank).then(|| strides.clone());
        }
        let mut strides = Vec::with_capacity(rank);
        let mut stride = 1u64;
        for dimension in &self.dimensions {
            if *dimension == 0 {
                return None;
            }
            strides.push(stride);
            stride = stride.checked_mul(*dimension)?;
        }
        Some(strides)
    }

    pub fn byte_len(&self) -> Option<u64> {
        let element = self.element_size()?;
        if self.dimensions.len() > MAX_TENSOR_RANK {
            return None;
        }
        if self.dimensions.is_empty() {
            return Some(element);
        }
        let strides = self.effective_strides()?;
        let mut last_index = 0u64;
        let mut previous_stride = None;
        for (dimension, stride) in self.dimensions.iter().zip(&strides) {
            if *dimension == 0 {
                return None;
            }
            if let Some(previous) = previous_stride
                && *stride < previous
            {
                return None;
            }
            previous_stride = Some(*stride);
            last_index = last_index.checked_add(dimension.checked_sub(1)?.checked_mul(*stride)?)?;
        }
        last_index.checked_add(1)?.checked_mul(element)
    }

    pub fn slice_elements(dimensions: &[u64]) -> Option<u64> {
        if dimensions.len() > MAX_TENSOR_RANK {
            return None;
        }
        if dimensions.is_empty() {
            return Some(1);
        }
        let mut elements = 1u64;
        for dimension in dimensions {
            if *dimension == 0 {
                return None;
            }
            elements = elements.checked_mul(*dimension)?;
        }
        Some(elements)
    }

    pub fn contains_slice(&self, origin: &[u64], dimensions: &[u64]) -> bool {
        origin.len() == self.dimensions.len()
            && dimensions.len() == self.dimensions.len()
            && origin.iter().zip(dimensions).zip(&self.dimensions).all(
                |((origin, dimension), bound)| {
                    *dimension > 0
                        && origin
                            .checked_add(*dimension)
                            .is_some_and(|end| end <= *bound)
                },
            )
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_rank_values(writer, &self.dimensions)?;
        match &self.strides {
            Some(strides) => {
                writer.bool(true);
                put_rank_values(writer, strides)?;
            }
            None => writer.bool(false),
        }
        writer.u32(self.data_type);
        writer.u64(self.usage);
        writer.u64(self.resource_options);
        match self.buffer {
            Some(buffer) => {
                writer.bool(true);
                buffer.encode(writer);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let dimensions = get_rank_values(reader)?;
        let strides = if reader.bool()? {
            Some(get_rank_values(reader)?)
        } else {
            None
        };
        let data_type = reader.u32()?;
        let usage = reader.u64()?;
        let resource_options = reader.u64()?;
        let buffer = if reader.bool()? {
            Some(TensorBuffer::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            dimensions,
            strides,
            data_type,
            usage,
            resource_options,
            buffer,
        })
    }
}
