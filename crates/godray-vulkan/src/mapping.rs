use std::collections::HashMap;
use std::ffi::c_void;

use ash::vk;
use godray_core::ObjectId;
use godray_model::vulkan::mapping::{
    RawConstantOffset, RawHeapData, RawIndirectAddress, RawIndirectIndex, RawIndirectIndexArray,
    RawMappingSourceData, RawPushIndex, RawShaderMapping, RawShaderMappingInfo,
    RawShaderRecordIndex, STRUCTURE_TYPE_DESCRIPTOR_SET_AND_BINDING_MAPPING,
    STRUCTURE_TYPE_SHADER_DESCRIPTOR_SET_AND_BINDING_MAPPING_INFO,
};
use godray_model::vulkan::push_bank::{
    PushConstantBankInfoNv, STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV,
};
use godray_model::vulkan::{MappingSource, Sampler, ShaderMapping};

use crate::error::Error;
use crate::sampler::SamplerBuild;

pub struct MappingBuild {
    header: RawShaderMappingInfo,
    mappings: Vec<RawShaderMapping>,
    samplers: Vec<SamplerBuild>,
    banks: Vec<PushConstantBankInfoNv>,
}

impl MappingBuild {
    pub fn build(
        mappings: &[ShaderMapping],
        ycbcr_conversions: &HashMap<ObjectId, vk::SamplerYcbcrConversion>,
        border_color_swizzle: bool,
    ) -> Result<Option<Self>, Error> {
        if mappings.is_empty() {
            return Ok(None);
        }
        let mut samplers = Vec::with_capacity(mappings.len());
        let mut raw_mappings = Vec::with_capacity(mappings.len());
        let mut banks = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            let sampler = match embedded_sampler(&mapping.source) {
                Some(sampler) => {
                    let build = SamplerBuild::build(
                        sampler,
                        |id| ycbcr_conversions.get(&id).copied(),
                        None,
                        border_color_swizzle,
                    )?;
                    samplers.push(build);
                    Some(
                        samplers
                            .last()
                            .expect("sampler was just pushed")
                            .as_ptr()
                            .cast::<c_void>(),
                    )
                }
                None => None,
            };
            let bank = if mapping.push_bank == 0 {
                None
            } else {
                banks.push(PushConstantBankInfoNv {
                    s_type: STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV,
                    p_next: std::ptr::null(),
                    bank: mapping.push_bank,
                });
                Some(banks.last().expect("push constant bank was just pushed")
                    as *const PushConstantBankInfoNv)
            };
            raw_mappings.push(RawShaderMapping {
                s_type: STRUCTURE_TYPE_DESCRIPTOR_SET_AND_BINDING_MAPPING,
                p_next: bank
                    .map(|bank| bank.cast::<c_void>())
                    .unwrap_or(std::ptr::null()),
                descriptor_set: mapping.descriptor_set,
                first_binding: mapping.first_binding,
                binding_count: mapping.binding_count,
                resource_mask: mapping.resource_mask,
                source: mapping.source.code(),
                source_data: source_data(&mapping.source, sampler)?,
            });
        }
        let header = RawShaderMappingInfo {
            s_type: STRUCTURE_TYPE_SHADER_DESCRIPTOR_SET_AND_BINDING_MAPPING_INFO,
            p_next: std::ptr::null(),
            mapping_count: u32::try_from(raw_mappings.len())
                .map_err(|_| Error::UnsupportedCapture("too many shader mappings".to_owned()))?,
            mappings: raw_mappings.as_ptr(),
        };
        Ok(Some(Self {
            header,
            mappings: raw_mappings,
            samplers,
            banks,
        }))
    }

    pub fn as_ptr(&self) -> *const c_void {
        debug_assert_eq!(self.header.mappings, self.mappings.as_ptr());
        debug_assert_eq!(self.header.mapping_count as usize, self.mappings.len());
        let _ = &self.samplers;
        let _ = &self.banks;
        (&self.header as *const RawShaderMappingInfo).cast::<c_void>()
    }

    pub fn set_next(&mut self, next: *const c_void) {
        self.header.p_next = next;
    }
}

fn embedded_sampler(source: &MappingSource) -> Option<&Sampler> {
    match source {
        MappingSource::ConstantOffset { sampler, .. }
        | MappingSource::PushIndex { sampler, .. }
        | MappingSource::IndirectIndex { sampler, .. }
        | MappingSource::IndirectIndexArray { sampler, .. }
        | MappingSource::ShaderRecordIndex { sampler, .. } => sampler.as_ref(),
        _ => None,
    }
}

fn source_data(
    source: &MappingSource,
    sampler: Option<*const c_void>,
) -> Result<RawMappingSourceData, Error> {
    Ok(match source {
        MappingSource::ConstantOffset {
            heap_offset,
            heap_array_stride,
            sampler_heap_offset,
            sampler_heap_array_stride,
            ..
        } => RawMappingSourceData {
            constant_offset: RawConstantOffset {
                heap_offset: *heap_offset,
                heap_array_stride: *heap_array_stride,
                embedded_sampler: sampler.unwrap_or(std::ptr::null()),
                sampler_heap_offset: *sampler_heap_offset,
                sampler_heap_array_stride: *sampler_heap_array_stride,
            },
        },
        MappingSource::PushIndex {
            heap_offset,
            push_offset,
            heap_index_stride,
            heap_array_stride,
            use_combined_image_sampler_index,
            sampler_heap_offset,
            sampler_push_offset,
            sampler_heap_index_stride,
            sampler_heap_array_stride,
            ..
        } => RawMappingSourceData {
            push_index: RawPushIndex {
                heap_offset: *heap_offset,
                push_offset: *push_offset,
                heap_index_stride: *heap_index_stride,
                heap_array_stride: *heap_array_stride,
                embedded_sampler: sampler.unwrap_or(std::ptr::null()),
                use_combined_image_sampler_index: u32::from(*use_combined_image_sampler_index),
                sampler_heap_offset: *sampler_heap_offset,
                sampler_push_offset: *sampler_push_offset,
                sampler_heap_index_stride: *sampler_heap_index_stride,
                sampler_heap_array_stride: *sampler_heap_array_stride,
            },
        },
        MappingSource::IndirectIndex {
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
            ..
        } => RawMappingSourceData {
            indirect_index: RawIndirectIndex {
                heap_offset: *heap_offset,
                push_offset: *push_offset,
                address_offset: *address_offset,
                heap_index_stride: *heap_index_stride,
                heap_array_stride: *heap_array_stride,
                embedded_sampler: sampler.unwrap_or(std::ptr::null()),
                use_combined_image_sampler_index: u32::from(*use_combined_image_sampler_index),
                sampler_heap_offset: *sampler_heap_offset,
                sampler_push_offset: *sampler_push_offset,
                sampler_address_offset: *sampler_address_offset,
                sampler_heap_index_stride: *sampler_heap_index_stride,
                sampler_heap_array_stride: *sampler_heap_array_stride,
            },
        },
        MappingSource::IndirectIndexArray {
            heap_offset,
            push_offset,
            address_offset,
            heap_index_stride,
            use_combined_image_sampler_index,
            sampler_heap_offset,
            sampler_push_offset,
            sampler_address_offset,
            sampler_heap_index_stride,
            ..
        } => RawMappingSourceData {
            indirect_index_array: RawIndirectIndexArray {
                heap_offset: *heap_offset,
                push_offset: *push_offset,
                address_offset: *address_offset,
                heap_index_stride: *heap_index_stride,
                embedded_sampler: sampler.unwrap_or(std::ptr::null()),
                use_combined_image_sampler_index: u32::from(*use_combined_image_sampler_index),
                sampler_heap_offset: *sampler_heap_offset,
                sampler_push_offset: *sampler_push_offset,
                sampler_address_offset: *sampler_address_offset,
                sampler_heap_index_stride: *sampler_heap_index_stride,
            },
        },
        MappingSource::ResourceHeapData {
            heap_offset,
            push_offset,
        } => RawMappingSourceData {
            heap_data: RawHeapData {
                heap_offset: *heap_offset,
                push_offset: *push_offset,
            },
        },
        MappingSource::PushData { offset } => RawMappingSourceData {
            push_data_offset: *offset,
        },
        MappingSource::PushAddress { offset } => RawMappingSourceData {
            push_address_offset: *offset,
        },
        MappingSource::IndirectAddress {
            push_offset,
            address_offset,
        } => RawMappingSourceData {
            indirect_address: RawIndirectAddress {
                push_offset: *push_offset,
                address_offset: *address_offset,
            },
        },
        MappingSource::ShaderRecordIndex {
            heap_offset,
            shader_record_offset,
            heap_index_stride,
            heap_array_stride,
            use_combined_image_sampler_index,
            sampler_heap_offset,
            sampler_shader_record_offset,
            sampler_heap_index_stride,
            sampler_heap_array_stride,
            ..
        } => RawMappingSourceData {
            shader_record_index: RawShaderRecordIndex {
                heap_offset: *heap_offset,
                shader_record_offset: *shader_record_offset,
                heap_index_stride: *heap_index_stride,
                heap_array_stride: *heap_array_stride,
                embedded_sampler: sampler.unwrap_or(std::ptr::null()),
                use_combined_image_sampler_index: u32::from(*use_combined_image_sampler_index),
                sampler_heap_offset: *sampler_heap_offset,
                sampler_shader_record_offset: *sampler_shader_record_offset,
                sampler_heap_index_stride: *sampler_heap_index_stride,
                sampler_heap_array_stride: *sampler_heap_array_stride,
            },
        },
        MappingSource::ShaderRecordData { offset } => RawMappingSourceData {
            shader_record_data_offset: *offset,
        },
        MappingSource::ShaderRecordAddress { offset } => RawMappingSourceData {
            shader_record_address_offset: *offset,
        },
    })
}
