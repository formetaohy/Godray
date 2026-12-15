use std::ffi::c_void;

use ash::vk;
use lampas_model::vulkan::mapping::{
    RawConstantOffset, RawHeapData, RawIndirectAddress, RawIndirectIndex, RawIndirectIndexArray,
    RawMappingSourceData, RawPushIndex, RawShaderMapping, RawShaderMappingInfo,
    RawShaderRecordIndex, STRUCTURE_TYPE_DESCRIPTOR_SET_AND_BINDING_MAPPING,
    STRUCTURE_TYPE_SHADER_DESCRIPTOR_SET_AND_BINDING_MAPPING_INFO,
};
use lampas_model::vulkan::{MappingSource, Sampler, ShaderMapping};

use crate::error::Error;

pub struct MappingBuild {
    header: RawShaderMappingInfo,
    mappings: Vec<RawShaderMapping>,
    samplers: Vec<vk::SamplerCreateInfo<'static>>,
}

impl MappingBuild {
    pub fn build(mappings: &[ShaderMapping]) -> Result<Option<Self>, Error> {
        if mappings.is_empty() {
            return Ok(None);
        }
        let mut samplers = Vec::with_capacity(mappings.len());
        let mut raw_mappings = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            let sampler = match embedded_sampler(&mapping.source) {
                Some(sampler) => {
                    samplers.push(sampler_info(sampler)?);
                    Some(
                        (samplers.last().expect("sampler was just pushed")
                            as *const vk::SamplerCreateInfo<'static>)
                            .cast::<c_void>(),
                    )
                }
                None => None,
            };
            raw_mappings.push(RawShaderMapping {
                s_type: STRUCTURE_TYPE_DESCRIPTOR_SET_AND_BINDING_MAPPING,
                p_next: std::ptr::null(),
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
        }))
    }

    pub fn as_ptr(&self) -> *const c_void {
        debug_assert_eq!(self.header.mappings, self.mappings.as_ptr());
        debug_assert_eq!(self.header.mapping_count as usize, self.mappings.len());
        let _ = &self.samplers;
        (&self.header as *const RawShaderMappingInfo).cast::<c_void>()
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

fn sampler_info(sampler: &Sampler) -> Result<vk::SamplerCreateInfo<'static>, Error> {
    if sampler.custom_border_color.is_some()
        || sampler.custom_border_color_index.is_some()
        || sampler.reduction_mode.is_some()
        || sampler.ycbcr_conversion.is_some()
    {
        return Err(Error::UnsupportedCapture(
            "a descriptor heap mapping embedded sampler carried pNext structures, which replay does not model"
                .to_owned(),
        ));
    }
    Ok(vk::SamplerCreateInfo::default()
        .mag_filter(vk::Filter::from_raw(sampler.mag_filter as i32))
        .min_filter(vk::Filter::from_raw(sampler.min_filter as i32))
        .mipmap_mode(vk::SamplerMipmapMode::from_raw(sampler.mipmap_mode as i32))
        .address_mode_u(vk::SamplerAddressMode::from_raw(sampler.address_u as i32))
        .address_mode_v(vk::SamplerAddressMode::from_raw(sampler.address_v as i32))
        .address_mode_w(vk::SamplerAddressMode::from_raw(sampler.address_w as i32))
        .anisotropy_enable(sampler.anisotropy_enable)
        .max_anisotropy(sampler.anisotropy.max(1.0))
        .compare_enable(sampler.compare_enable)
        .compare_op(vk::CompareOp::from_raw(sampler.compare as i32))
        .mip_lod_bias(sampler.mip_lod_bias)
        .min_lod(sampler.min_lod)
        .max_lod(sampler.max_lod)
        .border_color(vk::BorderColor::from_raw(sampler.border_color as i32))
        .unnormalized_coordinates(sampler.unnormalized))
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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::mapping::{
        RawConstantOffset, SOURCE_CONSTANT_OFFSET, SOURCE_PUSH_DATA,
    };

    fn mapping(source: MappingSource) -> ShaderMapping {
        ShaderMapping {
            descriptor_set: 2,
            first_binding: 3,
            binding_count: 4,
            resource_mask: 5,
            source,
        }
    }

    fn sampler() -> Sampler {
        Sampler {
            mag_filter: 0,
            min_filter: 1,
            mipmap_mode: 0,
            address_u: 0,
            address_v: 0,
            address_w: 0,
            anisotropy_enable: false,
            anisotropy: 1.0,
            compare_enable: false,
            compare: 0,
            mip_lod_bias: 0.0,
            min_lod: 0.0,
            max_lod: 0.0,
            border_color: 0,
            unnormalized: false,
            custom_border_color: None,
            custom_border_color_index: None,
            reduction_mode: None,
            ycbcr_conversion: None,
        }
    }

    #[test]
    fn build_lays_out_mappings_and_sampler_pointer() {
        let source = MappingSource::ConstantOffset {
            heap_offset: 8,
            heap_array_stride: 16,
            sampler_heap_offset: 24,
            sampler_heap_array_stride: 32,
            sampler: Some(sampler()),
        };
        let build = MappingBuild::build(&[mapping(source)]).unwrap().unwrap();
        let header = unsafe { &*(build.as_ptr() as *const RawShaderMappingInfo) };
        assert_eq!(header.mapping_count, 1);
        let raw = unsafe { &*header.mappings };
        assert_eq!(raw.source, SOURCE_CONSTANT_OFFSET);
        let source_data = unsafe { &raw.source_data.constant_offset };
        assert_eq!(source_data.heap_offset, 8);
        assert_eq!(source_data.heap_array_stride, 16);
        assert_eq!(source_data.sampler_heap_offset, 24);
        assert_eq!(source_data.sampler_heap_array_stride, 32);
        assert!(!source_data.embedded_sampler.is_null());
        let sampler = unsafe {
            &*source_data
                .embedded_sampler
                .cast::<vk::SamplerCreateInfo<'_>>()
        };
        assert_eq!(sampler.min_filter.as_raw(), vk::Filter::LINEAR.as_raw());
    }

    #[test]
    fn build_encodes_push_data_without_a_sampler() {
        let build = MappingBuild::build(&[mapping(MappingSource::PushData { offset: 7 })])
            .unwrap()
            .unwrap();
        let header = unsafe { &*(build.as_ptr() as *const RawShaderMappingInfo) };
        let raw = unsafe { &*header.mappings };
        assert_eq!(raw.source, SOURCE_PUSH_DATA);
        assert_eq!(unsafe { raw.source_data.push_data_offset }, 7);
    }

    #[test]
    fn build_rejects_embedded_sampler_chains() {
        let mut sampler = sampler();
        sampler.reduction_mode = Some(2);
        let source = MappingSource::ConstantOffset {
            heap_offset: 0,
            heap_array_stride: 0,
            sampler_heap_offset: 0,
            sampler_heap_array_stride: 0,
            sampler: Some(sampler),
        };
        let result = MappingBuild::build(&[mapping(source)]);
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));
    }

    #[test]
    fn empty_mappings_do_not_build_a_chain() {
        assert!(MappingBuild::build(&[]).unwrap().is_none());
    }

    #[test]
    fn raw_constant_offset_offsets_match_the_vulkan_abi() {
        assert_eq!(std::mem::offset_of!(RawConstantOffset, embedded_sampler), 8);
        assert_eq!(
            std::mem::offset_of!(RawConstantOffset, sampler_heap_offset),
            16
        );
    }
}
