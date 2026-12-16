use std::ffi::c_void;

use lampas_core::binary::{Reader, Writer};

use super::object::Sampler;
use crate::codec::{get_vec, put_vec};
use crate::error::{Error, Result};

pub const STRUCTURE_TYPE_DESCRIPTOR_SET_AND_BINDING_MAPPING: i32 = 1_000_135_005;
pub const STRUCTURE_TYPE_SHADER_DESCRIPTOR_SET_AND_BINDING_MAPPING_INFO: i32 = 1_000_135_006;

pub const SOURCE_CONSTANT_OFFSET: u32 = 0;
pub const SOURCE_PUSH_INDEX: u32 = 1;
pub const SOURCE_INDIRECT_INDEX: u32 = 2;
pub const SOURCE_INDIRECT_INDEX_ARRAY: u32 = 3;
pub const SOURCE_RESOURCE_HEAP_DATA: u32 = 4;
pub const SOURCE_PUSH_DATA: u32 = 5;
pub const SOURCE_PUSH_ADDRESS: u32 = 6;
pub const SOURCE_INDIRECT_ADDRESS: u32 = 7;
pub const SOURCE_SHADER_RECORD_INDEX: u32 = 8;
pub const SOURCE_SHADER_RECORD_DATA: u32 = 9;
pub const SOURCE_SHADER_RECORD_ADDRESS: u32 = 10;

#[derive(Clone, Debug)]
pub struct ShaderMapping {
    pub descriptor_set: u32,
    pub first_binding: u32,
    pub binding_count: u32,
    pub resource_mask: u32,
    pub push_bank: u32,
    pub source: MappingSource,
}

#[derive(Clone, Debug)]
pub enum MappingSource {
    ConstantOffset {
        heap_offset: u32,
        heap_array_stride: u32,
        sampler_heap_offset: u32,
        sampler_heap_array_stride: u32,
        sampler: Option<Sampler>,
    },
    PushIndex {
        heap_offset: u32,
        push_offset: u32,
        heap_index_stride: u32,
        heap_array_stride: u32,
        use_combined_image_sampler_index: bool,
        sampler_heap_offset: u32,
        sampler_push_offset: u32,
        sampler_heap_index_stride: u32,
        sampler_heap_array_stride: u32,
        sampler: Option<Sampler>,
    },
    IndirectIndex {
        heap_offset: u32,
        push_offset: u32,
        address_offset: u32,
        heap_index_stride: u32,
        heap_array_stride: u32,
        use_combined_image_sampler_index: bool,
        sampler_heap_offset: u32,
        sampler_push_offset: u32,
        sampler_address_offset: u32,
        sampler_heap_index_stride: u32,
        sampler_heap_array_stride: u32,
        sampler: Option<Sampler>,
    },
    IndirectIndexArray {
        heap_offset: u32,
        push_offset: u32,
        address_offset: u32,
        heap_index_stride: u32,
        use_combined_image_sampler_index: bool,
        sampler_heap_offset: u32,
        sampler_push_offset: u32,
        sampler_address_offset: u32,
        sampler_heap_index_stride: u32,
        sampler: Option<Sampler>,
    },
    ResourceHeapData {
        heap_offset: u32,
        push_offset: u32,
    },
    PushData {
        offset: u32,
    },
    PushAddress {
        offset: u32,
    },
    IndirectAddress {
        push_offset: u32,
        address_offset: u32,
    },
    ShaderRecordIndex {
        heap_offset: u32,
        shader_record_offset: u32,
        heap_index_stride: u32,
        heap_array_stride: u32,
        use_combined_image_sampler_index: bool,
        sampler_heap_offset: u32,
        sampler_shader_record_offset: u32,
        sampler_heap_index_stride: u32,
        sampler_heap_array_stride: u32,
        sampler: Option<Sampler>,
    },
    ShaderRecordData {
        offset: u32,
    },
    ShaderRecordAddress {
        offset: u32,
    },
}

impl MappingSource {
    pub const fn code(&self) -> u32 {
        match self {
            Self::ConstantOffset { .. } => SOURCE_CONSTANT_OFFSET,
            Self::PushIndex { .. } => SOURCE_PUSH_INDEX,
            Self::IndirectIndex { .. } => SOURCE_INDIRECT_INDEX,
            Self::IndirectIndexArray { .. } => SOURCE_INDIRECT_INDEX_ARRAY,
            Self::ResourceHeapData { .. } => SOURCE_RESOURCE_HEAP_DATA,
            Self::PushData { .. } => SOURCE_PUSH_DATA,
            Self::PushAddress { .. } => SOURCE_PUSH_ADDRESS,
            Self::IndirectAddress { .. } => SOURCE_INDIRECT_ADDRESS,
            Self::ShaderRecordIndex { .. } => SOURCE_SHADER_RECORD_INDEX,
            Self::ShaderRecordData { .. } => SOURCE_SHADER_RECORD_DATA,
            Self::ShaderRecordAddress { .. } => SOURCE_SHADER_RECORD_ADDRESS,
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.code());
        match self {
            Self::ConstantOffset {
                heap_offset,
                heap_array_stride,
                sampler_heap_offset,
                sampler_heap_array_stride,
                sampler,
            } => {
                writer.u32(*heap_offset);
                writer.u32(*heap_array_stride);
                writer.u32(*sampler_heap_offset);
                writer.u32(*sampler_heap_array_stride);
                encode_sampler(writer, sampler)?;
            }
            Self::PushIndex {
                heap_offset,
                push_offset,
                heap_index_stride,
                heap_array_stride,
                use_combined_image_sampler_index,
                sampler_heap_offset,
                sampler_push_offset,
                sampler_heap_index_stride,
                sampler_heap_array_stride,
                sampler,
            } => {
                writer.u32(*heap_offset);
                writer.u32(*push_offset);
                writer.u32(*heap_index_stride);
                writer.u32(*heap_array_stride);
                writer.bool(*use_combined_image_sampler_index);
                writer.u32(*sampler_heap_offset);
                writer.u32(*sampler_push_offset);
                writer.u32(*sampler_heap_index_stride);
                writer.u32(*sampler_heap_array_stride);
                encode_sampler(writer, sampler)?;
            }
            Self::IndirectIndex {
                heap_offset,
                push_offset,
                address_offset,
                heap_index_stride,
                heap_array_stride,
                use_combined_image_sampler_index,
                sampler_heap_offset,
                sampler_push_offset,
                sampler_address_offset,
                sampler_heap_index_stride,
                sampler_heap_array_stride,
                sampler,
            } => {
                writer.u32(*heap_offset);
                writer.u32(*push_offset);
                writer.u32(*address_offset);
                writer.u32(*heap_index_stride);
                writer.u32(*heap_array_stride);
                writer.bool(*use_combined_image_sampler_index);
                writer.u32(*sampler_heap_offset);
                writer.u32(*sampler_push_offset);
                writer.u32(*sampler_address_offset);
                writer.u32(*sampler_heap_index_stride);
                writer.u32(*sampler_heap_array_stride);
                encode_sampler(writer, sampler)?;
            }
            Self::IndirectIndexArray {
                heap_offset,
                push_offset,
                address_offset,
                heap_index_stride,
                use_combined_image_sampler_index,
                sampler_heap_offset,
                sampler_push_offset,
                sampler_address_offset,
                sampler_heap_index_stride,
                sampler,
            } => {
                writer.u32(*heap_offset);
                writer.u32(*push_offset);
                writer.u32(*address_offset);
                writer.u32(*heap_index_stride);
                writer.bool(*use_combined_image_sampler_index);
                writer.u32(*sampler_heap_offset);
                writer.u32(*sampler_push_offset);
                writer.u32(*sampler_address_offset);
                writer.u32(*sampler_heap_index_stride);
                encode_sampler(writer, sampler)?;
            }
            Self::ResourceHeapData {
                heap_offset,
                push_offset,
            } => {
                writer.u32(*heap_offset);
                writer.u32(*push_offset);
            }
            Self::PushData { offset } | Self::PushAddress { offset } => writer.u32(*offset),
            Self::IndirectAddress {
                push_offset,
                address_offset,
            } => {
                writer.u32(*push_offset);
                writer.u32(*address_offset);
            }
            Self::ShaderRecordIndex {
                heap_offset,
                shader_record_offset,
                heap_index_stride,
                heap_array_stride,
                use_combined_image_sampler_index,
                sampler_heap_offset,
                sampler_shader_record_offset,
                sampler_heap_index_stride,
                sampler_heap_array_stride,
                sampler,
            } => {
                writer.u32(*heap_offset);
                writer.u32(*shader_record_offset);
                writer.u32(*heap_index_stride);
                writer.u32(*heap_array_stride);
                writer.bool(*use_combined_image_sampler_index);
                writer.u32(*sampler_heap_offset);
                writer.u32(*sampler_shader_record_offset);
                writer.u32(*sampler_heap_index_stride);
                writer.u32(*sampler_heap_array_stride);
                encode_sampler(writer, sampler)?;
            }
            Self::ShaderRecordData { offset } | Self::ShaderRecordAddress { offset } => {
                writer.u32(*offset);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let source = reader.u32()?;
        Ok(match source {
            SOURCE_CONSTANT_OFFSET => Self::ConstantOffset {
                heap_offset: reader.u32()?,
                heap_array_stride: reader.u32()?,
                sampler_heap_offset: reader.u32()?,
                sampler_heap_array_stride: reader.u32()?,
                sampler: decode_sampler(reader)?,
            },
            SOURCE_PUSH_INDEX => Self::PushIndex {
                heap_offset: reader.u32()?,
                push_offset: reader.u32()?,
                heap_index_stride: reader.u32()?,
                heap_array_stride: reader.u32()?,
                use_combined_image_sampler_index: reader.bool()?,
                sampler_heap_offset: reader.u32()?,
                sampler_push_offset: reader.u32()?,
                sampler_heap_index_stride: reader.u32()?,
                sampler_heap_array_stride: reader.u32()?,
                sampler: decode_sampler(reader)?,
            },
            SOURCE_INDIRECT_INDEX => Self::IndirectIndex {
                heap_offset: reader.u32()?,
                push_offset: reader.u32()?,
                address_offset: reader.u32()?,
                heap_index_stride: reader.u32()?,
                heap_array_stride: reader.u32()?,
                use_combined_image_sampler_index: reader.bool()?,
                sampler_heap_offset: reader.u32()?,
                sampler_push_offset: reader.u32()?,
                sampler_address_offset: reader.u32()?,
                sampler_heap_index_stride: reader.u32()?,
                sampler_heap_array_stride: reader.u32()?,
                sampler: decode_sampler(reader)?,
            },
            SOURCE_INDIRECT_INDEX_ARRAY => Self::IndirectIndexArray {
                heap_offset: reader.u32()?,
                push_offset: reader.u32()?,
                address_offset: reader.u32()?,
                heap_index_stride: reader.u32()?,
                use_combined_image_sampler_index: reader.bool()?,
                sampler_heap_offset: reader.u32()?,
                sampler_push_offset: reader.u32()?,
                sampler_address_offset: reader.u32()?,
                sampler_heap_index_stride: reader.u32()?,
                sampler: decode_sampler(reader)?,
            },
            SOURCE_RESOURCE_HEAP_DATA => Self::ResourceHeapData {
                heap_offset: reader.u32()?,
                push_offset: reader.u32()?,
            },
            SOURCE_PUSH_DATA => Self::PushData {
                offset: reader.u32()?,
            },
            SOURCE_PUSH_ADDRESS => Self::PushAddress {
                offset: reader.u32()?,
            },
            SOURCE_INDIRECT_ADDRESS => Self::IndirectAddress {
                push_offset: reader.u32()?,
                address_offset: reader.u32()?,
            },
            SOURCE_SHADER_RECORD_INDEX => Self::ShaderRecordIndex {
                heap_offset: reader.u32()?,
                shader_record_offset: reader.u32()?,
                heap_index_stride: reader.u32()?,
                heap_array_stride: reader.u32()?,
                use_combined_image_sampler_index: reader.bool()?,
                sampler_heap_offset: reader.u32()?,
                sampler_shader_record_offset: reader.u32()?,
                sampler_heap_index_stride: reader.u32()?,
                sampler_heap_array_stride: reader.u32()?,
                sampler: decode_sampler(reader)?,
            },
            SOURCE_SHADER_RECORD_DATA => Self::ShaderRecordData {
                offset: reader.u32()?,
            },
            SOURCE_SHADER_RECORD_ADDRESS => Self::ShaderRecordAddress {
                offset: reader.u32()?,
            },
            other => {
                return Err(Error::UnknownTag {
                    kind: "shader mapping source",
                    value: other,
                });
            }
        })
    }
}

impl ShaderMapping {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.descriptor_set);
        writer.u32(self.first_binding);
        writer.u32(self.binding_count);
        writer.u32(self.resource_mask);
        writer.u32(self.push_bank);
        self.source.encode(writer)
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            descriptor_set: reader.u32()?,
            first_binding: reader.u32()?,
            binding_count: reader.u32()?,
            resource_mask: reader.u32()?,
            push_bank: reader.u32()?,
            source: MappingSource::decode(reader)?,
        })
    }
}

pub fn encode_mappings(writer: &mut Writer, mappings: &[ShaderMapping]) -> Result<()> {
    put_vec(writer, mappings, |writer, mapping| mapping.encode(writer))
}

pub fn decode_mappings(reader: &mut Reader<'_>) -> Result<Vec<ShaderMapping>> {
    get_vec(reader, ShaderMapping::decode)
}

fn encode_sampler(writer: &mut Writer, sampler: &Option<Sampler>) -> Result<()> {
    match sampler {
        Some(sampler) => {
            writer.bool(true);
            sampler.encode_embedded(writer)
        }
        None => {
            writer.bool(false);
            Ok(())
        }
    }
}

fn decode_sampler(reader: &mut Reader<'_>) -> Result<Option<Sampler>> {
    match reader.bool()? {
        true => Ok(Some(Sampler::decode_embedded(reader)?)),
        false => Ok(None),
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawShaderMappingInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub mapping_count: u32,
    pub mappings: *const RawShaderMapping,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawShaderMapping {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub descriptor_set: u32,
    pub first_binding: u32,
    pub binding_count: u32,
    pub resource_mask: u32,
    pub source: u32,
    pub source_data: RawMappingSourceData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union RawMappingSourceData {
    pub constant_offset: RawConstantOffset,
    pub push_index: RawPushIndex,
    pub indirect_index: RawIndirectIndex,
    pub indirect_index_array: RawIndirectIndexArray,
    pub heap_data: RawHeapData,
    pub push_data_offset: u32,
    pub push_address_offset: u32,
    pub indirect_address: RawIndirectAddress,
    pub shader_record_index: RawShaderRecordIndex,
    pub shader_record_data_offset: u32,
    pub shader_record_address_offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawConstantOffset {
    pub heap_offset: u32,
    pub heap_array_stride: u32,
    pub embedded_sampler: *const c_void,
    pub sampler_heap_offset: u32,
    pub sampler_heap_array_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawPushIndex {
    pub heap_offset: u32,
    pub push_offset: u32,
    pub heap_index_stride: u32,
    pub heap_array_stride: u32,
    pub embedded_sampler: *const c_void,
    pub use_combined_image_sampler_index: u32,
    pub sampler_heap_offset: u32,
    pub sampler_push_offset: u32,
    pub sampler_heap_index_stride: u32,
    pub sampler_heap_array_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawIndirectIndex {
    pub heap_offset: u32,
    pub push_offset: u32,
    pub address_offset: u32,
    pub heap_index_stride: u32,
    pub heap_array_stride: u32,
    pub embedded_sampler: *const c_void,
    pub use_combined_image_sampler_index: u32,
    pub sampler_heap_offset: u32,
    pub sampler_push_offset: u32,
    pub sampler_address_offset: u32,
    pub sampler_heap_index_stride: u32,
    pub sampler_heap_array_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawIndirectIndexArray {
    pub heap_offset: u32,
    pub push_offset: u32,
    pub address_offset: u32,
    pub heap_index_stride: u32,
    pub embedded_sampler: *const c_void,
    pub use_combined_image_sampler_index: u32,
    pub sampler_heap_offset: u32,
    pub sampler_push_offset: u32,
    pub sampler_address_offset: u32,
    pub sampler_heap_index_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawHeapData {
    pub heap_offset: u32,
    pub push_offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawIndirectAddress {
    pub push_offset: u32,
    pub address_offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawShaderRecordIndex {
    pub heap_offset: u32,
    pub shader_record_offset: u32,
    pub heap_index_stride: u32,
    pub heap_array_stride: u32,
    pub embedded_sampler: *const c_void,
    pub use_combined_image_sampler_index: u32,
    pub sampler_heap_offset: u32,
    pub sampler_shader_record_offset: u32,
    pub sampler_heap_index_stride: u32,
    pub sampler_heap_array_stride: u32,
}

#[repr(C)]
struct RawHeader {
    s_type: i32,
    p_next: *const c_void,
}

pub fn raw_shader_mapping_info(next: *const c_void) -> Option<&'static RawShaderMappingInfo> {
    let mut node = next;
    while !node.is_null() {
        let header = unsafe { &*node.cast::<RawHeader>() };
        if header.s_type == STRUCTURE_TYPE_SHADER_DESCRIPTOR_SET_AND_BINDING_MAPPING_INFO {
            return Some(unsafe { &*node.cast::<RawShaderMappingInfo>() });
        }
        node = header.p_next;
    }
    None
}

pub fn raw_mappings(info: &RawShaderMappingInfo) -> Option<&[RawShaderMapping]> {
    if info.mapping_count == 0 {
        return Some(&[]);
    }
    if info.mappings.is_null() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(info.mappings, info.mapping_count as usize) })
}
