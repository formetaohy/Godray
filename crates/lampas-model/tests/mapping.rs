use std::mem::{offset_of, size_of};

use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_model::Error;
use lampas_model::vulkan::mapping::{
    RawIndirectIndex, RawMappingSourceData, RawShaderMapping, RawShaderMappingInfo,
    RawShaderRecordIndex, STRUCTURE_TYPE_DESCRIPTOR_SET_AND_BINDING_MAPPING,
    STRUCTURE_TYPE_SHADER_DESCRIPTOR_SET_AND_BINDING_MAPPING_INFO, decode_mappings,
    encode_mappings,
};
use lampas_model::vulkan::{MappingSource, Sampler, ShaderMapping};

fn sampler() -> Sampler {
    Sampler {
        mag_filter: 0,
        min_filter: 1,
        mipmap_mode: 0,
        address_u: 2,
        address_v: 3,
        address_w: 4,
        anisotropy_enable: true,
        anisotropy: 8.0,
        compare_enable: false,
        compare: 0,
        mip_lod_bias: 0.25,
        min_lod: 0.0,
        max_lod: 16.0,
        border_color: 1,
        unnormalized: false,
        custom_border_color: None,
        custom_border_color_index: None,
        reduction_mode: None,
        ycbcr_conversion: Some(ObjectId::from_raw(9)),
    }
}

fn mappings() -> Vec<ShaderMapping> {
    vec![
        ShaderMapping {
            descriptor_set: 0,
            first_binding: 1,
            binding_count: 2,
            resource_mask: 0x3,
            push_bank: 0,
            source: MappingSource::ConstantOffset {
                heap_offset: 16,
                heap_array_stride: 24,
                sampler_heap_offset: 32,
                sampler_heap_array_stride: 8,
                sampler: Some(sampler()),
            },
        },
        ShaderMapping {
            descriptor_set: 1,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x4,
            push_bank: 0,
            source: MappingSource::PushIndex {
                heap_offset: 1,
                push_offset: 2,
                heap_index_stride: 3,
                heap_array_stride: 4,
                use_combined_image_sampler_index: true,
                sampler_heap_offset: 5,
                sampler_push_offset: 6,
                sampler_heap_index_stride: 7,
                sampler_heap_array_stride: 8,
                sampler: Some(sampler()),
            },
        },
        ShaderMapping {
            descriptor_set: 2,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x8,
            push_bank: 0,
            source: MappingSource::IndirectIndex {
                heap_offset: 1,
                push_offset: 2,
                address_offset: 3,
                heap_index_stride: 4,
                heap_array_stride: 5,
                use_combined_image_sampler_index: false,
                sampler_heap_offset: 6,
                sampler_push_offset: 7,
                sampler_address_offset: 8,
                sampler_heap_index_stride: 9,
                sampler_heap_array_stride: 10,
                sampler: Some(sampler()),
            },
        },
        ShaderMapping {
            descriptor_set: 3,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x10,
            push_bank: 0,
            source: MappingSource::IndirectIndexArray {
                heap_offset: 1,
                push_offset: 2,
                address_offset: 3,
                heap_index_stride: 4,
                use_combined_image_sampler_index: true,
                sampler_heap_offset: 5,
                sampler_push_offset: 6,
                sampler_address_offset: 7,
                sampler_heap_index_stride: 8,
                sampler: Some(sampler()),
            },
        },
        ShaderMapping {
            descriptor_set: 4,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x20,
            push_bank: 0,
            source: MappingSource::ResourceHeapData {
                heap_offset: 1,
                push_offset: 2,
            },
        },
        ShaderMapping {
            descriptor_set: 5,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x20,
            push_bank: 0,
            source: MappingSource::PushData { offset: 7 },
        },
        ShaderMapping {
            descriptor_set: 6,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x40,
            push_bank: 0,
            source: MappingSource::PushAddress { offset: 8 },
        },
        ShaderMapping {
            descriptor_set: 7,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x40,
            push_bank: 0,
            source: MappingSource::IndirectAddress {
                push_offset: 9,
                address_offset: 10,
            },
        },
        ShaderMapping {
            descriptor_set: 8,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x80,
            push_bank: 0,
            source: MappingSource::ShaderRecordIndex {
                heap_offset: 1,
                shader_record_offset: 2,
                heap_index_stride: 3,
                heap_array_stride: 4,
                use_combined_image_sampler_index: true,
                sampler_heap_offset: 5,
                sampler_shader_record_offset: 6,
                sampler_heap_index_stride: 7,
                sampler_heap_array_stride: 8,
                sampler: Some(sampler()),
            },
        },
        ShaderMapping {
            descriptor_set: 9,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x20,
            push_bank: 0,
            source: MappingSource::ShaderRecordData { offset: 11 },
        },
        ShaderMapping {
            descriptor_set: 10,
            first_binding: 0,
            binding_count: 1,
            resource_mask: 0x100,
            push_bank: 3,
            source: MappingSource::ShaderRecordAddress { offset: 12 },
        },
    ]
}

#[test]
fn shader_mappings_round_trip_every_source_and_reject_unknown_codes() {
    let mappings = mappings();
    let mut writer = Writer::new();
    encode_mappings(&mut writer, &mappings).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = decode_mappings(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded.len(), mappings.len());
    for (decoded, expected) in decoded.iter().zip(&mappings) {
        assert_eq!(decoded.descriptor_set, expected.descriptor_set);
        assert_eq!(decoded.first_binding, expected.first_binding);
        assert_eq!(decoded.binding_count, expected.binding_count);
        assert_eq!(decoded.resource_mask, expected.resource_mask);
        assert_eq!(decoded.push_bank, expected.push_bank);
        assert_eq!(decoded.source.code(), expected.source.code());
    }
    let mut writer = Writer::new();
    encode_mappings(&mut writer, &decoded).unwrap();
    assert_eq!(writer.finish(), bytes);

    let mut writer = Writer::new();
    writer.u32(1);
    writer.u32(0);
    writer.u32(0);
    writer.u32(1);
    writer.u32(1);
    writer.u32(0);
    writer.u32(999);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert!(matches!(
        decode_mappings(&mut reader),
        Err(Error::UnknownTag {
            kind: "shader mapping source",
            value: 999
        })
    ));
}

#[test]
fn descriptor_heap_raw_layout_matches_the_vulkan_abi() {
    assert_eq!(offset_of!(RawShaderMappingInfo, mapping_count), 16);
    assert_eq!(offset_of!(RawShaderMappingInfo, mappings), 24);
    assert_eq!(offset_of!(RawShaderMapping, p_next), 8);
    assert_eq!(offset_of!(RawShaderMapping, descriptor_set), 16);
    assert_eq!(offset_of!(RawShaderMapping, source), 32);
    assert_eq!(offset_of!(RawShaderMapping, source_data), 40);
    assert_eq!(offset_of!(RawShaderRecordIndex, embedded_sampler), 16);
    assert_eq!(
        offset_of!(RawShaderRecordIndex, sampler_heap_array_stride),
        40
    );
    assert_eq!(offset_of!(RawIndirectIndex, embedded_sampler), 24);
    assert_eq!(offset_of!(RawIndirectIndex, sampler_heap_array_stride), 52);
    assert!(size_of::<RawMappingSourceData>() >= 56);
    assert_eq!(
        STRUCTURE_TYPE_DESCRIPTOR_SET_AND_BINDING_MAPPING,
        1_000_135_005
    );
    assert_eq!(
        STRUCTURE_TYPE_SHADER_DESCRIPTOR_SET_AND_BINDING_MAPPING_INFO,
        1_000_135_006
    );
}
