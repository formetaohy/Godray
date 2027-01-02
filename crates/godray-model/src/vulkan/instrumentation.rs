use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_vec, put_vec};
use crate::error::Result;

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INSTRUMENTATION_FEATURES_ARM: i32 = 1_000_607_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INSTRUMENTATION_PROPERTIES_ARM: i32 = 1_000_607_001;
pub const STRUCTURE_TYPE_SHADER_INSTRUMENTATION_CREATE_INFO_ARM: i32 = 1_000_607_002;
pub const STRUCTURE_TYPE_SHADER_INSTRUMENTATION_METRIC_DESCRIPTION_ARM: i32 = 1_000_607_003;

pub const MAX_DESCRIPTION_SIZE: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ShaderInstrumentationCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ShaderInstrumentationMetricDescriptionArm {
    pub s_type: i32,
    pub p_next: *mut std::ffi::c_void,
    pub name: [u8; MAX_DESCRIPTION_SIZE],
    pub description: [u8; MAX_DESCRIPTION_SIZE],
}

impl Default for ShaderInstrumentationMetricDescriptionArm {
    fn default() -> Self {
        Self {
            s_type: STRUCTURE_TYPE_SHADER_INSTRUMENTATION_METRIC_DESCRIPTION_ARM,
            p_next: std::ptr::null_mut(),
            name: [0; MAX_DESCRIPTION_SIZE],
            description: [0; MAX_DESCRIPTION_SIZE],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceShaderInstrumentationPropertiesArm {
    pub s_type: i32,
    pub p_next: *mut std::ffi::c_void,
    pub num_metrics: u32,
    pub per_basic_block_granularity: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ShaderInstrumentationMetricDataHeaderArm {
    pub result_index: u32,
    pub result_sub_index: u32,
    pub stages: u32,
    pub basic_block_index: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderInstrumentationMetric {
    pub name: String,
    pub description: String,
}

impl ShaderInstrumentationMetric {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.string(&self.description)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            description: reader.string()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderInstrumentation {
    pub metric_count: u32,
    pub metrics: Vec<ShaderInstrumentationMetric>,
}

impl ShaderInstrumentation {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.metric_count);
        put_vec(writer, &self.metrics, |writer, metric| {
            metric.encode(writer)
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let metric_count = reader.u32()?;
        Ok(Self {
            metric_count,
            metrics: get_vec(reader, ShaderInstrumentationMetric::decode)?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderInstrumentationMetricBlock {
    pub result_index: u32,
    pub result_sub_index: u32,
    pub stages: u32,
    pub basic_block_index: u32,
    pub counters: Vec<u64>,
}

impl ShaderInstrumentationMetricBlock {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.result_index);
        writer.u32(self.result_sub_index);
        writer.u32(self.stages);
        writer.u32(self.basic_block_index);
        put_vec(writer, &self.counters, |writer, value| {
            writer.u64(*value);
            Ok(())
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            result_index: reader.u32()?,
            result_sub_index: reader.u32()?,
            stages: reader.u32()?,
            basic_block_index: reader.u32()?,
            counters: get_vec(reader, |reader| Ok(reader.u64()?))?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderInstrumentationValues {
    pub instrumentation: ObjectId,
    pub result: i32,
    pub flags: u32,
    pub metric_count: u32,
    pub blocks: Vec<ShaderInstrumentationMetricBlock>,
}

impl Default for ShaderInstrumentationValues {
    fn default() -> Self {
        Self {
            instrumentation: ObjectId::NONE,
            result: 0,
            flags: 0,
            metric_count: 0,
            blocks: Vec::new(),
        }
    }
}

impl ShaderInstrumentationValues {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.instrumentation.raw());
        writer.i32(self.result);
        writer.u32(self.flags);
        writer.u32(self.metric_count);
        put_vec(writer, &self.blocks, |writer, block| block.encode(writer))
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            instrumentation: crate::vulkan::command::read_object(reader)?,
            result: reader.i32()?,
            flags: reader.u32()?,
            metric_count: reader.u32()?,
            blocks: get_vec(reader, ShaderInstrumentationMetricBlock::decode)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderInstrumentationProperties {
    pub num_metrics: u32,
    pub per_basic_block_granularity: bool,
}

impl ShaderInstrumentationProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.num_metrics);
        writer.bool(self.per_basic_block_granularity);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            num_metrics: reader.u32()?,
            per_basic_block_granularity: reader.bool()?,
        })
    }
}

pub fn description(bytes: &[u8; MAX_DESCRIPTION_SIZE]) -> String {
    let end = bytes
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

pub struct RawBlock {
    pub header: ShaderInstrumentationMetricDataHeaderArm,
    pub counters: Vec<u64>,
}

pub fn encode_blocks(blocks: &[RawBlock]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for block in blocks {
        bytes.extend_from_slice(&block.header.result_index.to_le_bytes());
        bytes.extend_from_slice(&block.header.result_sub_index.to_le_bytes());
        bytes.extend_from_slice(&block.header.stages.to_le_bytes());
        bytes.extend_from_slice(&block.header.basic_block_index.to_le_bytes());
        for counter in &block.counters {
            bytes.extend_from_slice(&counter.to_le_bytes());
        }
    }
    bytes
}

pub fn decode_blocks(
    data: &[u8],
    metric_count: u32,
) -> Option<Vec<ShaderInstrumentationMetricBlock>> {
    let metrics = usize::try_from(metric_count).ok()?;
    let stride = 16usize.checked_add(metrics.checked_mul(8)?)?;
    if !data.len().is_multiple_of(stride) {
        return None;
    }
    let mut blocks = Vec::new();
    for chunk in data.chunks_exact(stride) {
        let header = ShaderInstrumentationMetricDataHeaderArm {
            result_index: u32::from_le_bytes(chunk[0..4].try_into().ok()?),
            result_sub_index: u32::from_le_bytes(chunk[4..8].try_into().ok()?),
            stages: u32::from_le_bytes(chunk[8..12].try_into().ok()?),
            basic_block_index: u32::from_le_bytes(chunk[12..16].try_into().ok()?),
        };
        let mut counters = Vec::with_capacity(metrics);
        for index in 0..metrics {
            let start = 16 + index * 8;
            counters.push(u64::from_le_bytes(chunk[start..start + 8].try_into().ok()?));
        }
        blocks.push(ShaderInstrumentationMetricBlock {
            result_index: header.result_index,
            result_sub_index: header.result_sub_index,
            stages: header.stages,
            basic_block_index: header.basic_block_index,
            counters,
        });
    }
    Some(blocks)
}
