use std::ffi::c_void;

use ash::vk;
use lampas_model::vulkan::FeatureBlock;

use crate::feature_table::FEATURE_STRUCTS;

pub const STRUCTURE_HEADER_BYTES: usize = 16;
const LOADER_INSTANCE_CREATE_INFO: i32 = 47;
const LOADER_DEVICE_CREATE_INFO: i32 = 48;

pub struct FeatureChain {
    pub blocks: Vec<FeatureBlock>,
    pub unknown: Vec<u32>,
}

impl FeatureChain {
    pub fn read(info: &vk::DeviceCreateInfo<'_>) -> Self {
        let mut chain = Self {
            blocks: Vec::new(),
            unknown: Vec::new(),
        };
        let mut node = info.p_next.cast::<Header>();
        while !node.is_null() {
            let header = unsafe { &*node };
            let structure_type = header.s_type;
            node = header.p_next.cast::<Header>();
            if structure_type == LOADER_INSTANCE_CREATE_INFO
                || structure_type == LOADER_DEVICE_CREATE_INFO
                || structure_type
                    == lampas_model::vulkan::external_compute::STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV
                || structure_type == vk::StructureType::DEVICE_GROUP_DEVICE_CREATE_INFO.as_raw()
            {
                continue;
            }
            if std::env::var_os("LAMPAS_TRACE_FEATURES").is_some() {
                eprintln!("trace feature {structure_type}");
            }
            match feature_size(structure_type) {
                Some((name, size)) => {
                    let values = read_values(header, size);
                    chain.blocks.push(FeatureBlock::of(
                        structure_type as u32,
                        format!("VK_STRUCTURE_TYPE_{name}"),
                        values,
                    ));
                }
                None => {
                    crate::state::warning_now(format!(
                        "the device creation chain carries structure type {structure_type}, which lampas does not recognize, so replay cannot rebuild the device it describes"
                    ));
                    chain.unknown.push(structure_type as u32);
                }
            }
        }
        if info.p_enabled_features.is_null() {
            return chain;
        }
        let core = unsafe { &*info.p_enabled_features };
        let core_block = FeatureBlock::of(
            vk::StructureType::PHYSICAL_DEVICE_FEATURES_2.as_raw() as u32,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2",
            read_core_values(core),
        );
        match chain.blocks.iter_mut().find(|block| {
            block.structure_type == vk::StructureType::PHYSICAL_DEVICE_FEATURES_2.as_raw() as u32
        }) {
            Some(block) => {
                for (target, value) in block.values.iter_mut().zip(core_block.values) {
                    *target = value;
                }
            }
            None => chain.blocks.insert(0, core_block),
        }
        chain
    }
}

#[repr(C)]
struct Header {
    s_type: i32,
    p_next: *const c_void,
}

fn feature_size(structure_type: i32) -> Option<(&'static str, usize)> {
    FEATURE_STRUCTS
        .iter()
        .find(|(candidate, _, _)| *candidate == structure_type)
        .map(|(_, name, size)| (*name, *size))
        .filter(|(_, size)| size % 4 == 0 && *size > 0)
}

fn read_values(header: &Header, bytes: usize) -> Vec<u32> {
    let count = bytes / 4;
    let base =
        unsafe { (header as *const Header as *const u8).add(STRUCTURE_HEADER_BYTES) as *const u32 };
    unsafe { std::slice::from_raw_parts(base, count) }.to_vec()
}

fn read_core_values(features: &vk::PhysicalDeviceFeatures) -> Vec<u32> {
    let base = features as *const vk::PhysicalDeviceFeatures as *const u32;
    let count = size_of::<vk::PhysicalDeviceFeatures>() / 4;
    unsafe { std::slice::from_raw_parts(base, count) }.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESCRIPTOR_HEAP: i32 = 1_000_135_009;
    const DEPTH_CLAMP: i32 = 1_000_582_000;
    const GENERATED_COMMANDS: i32 = 1_000_572_000;
    const DEVICE_ADDRESS_COMMANDS: i32 = 1_000_318_006;
    const RAY_TRACING_INVOCATION_REORDER: i32 = 1_000_581_000;
    const VULKAN_1_4: i32 = 55;

    #[repr(C)]
    struct DescriptorHeapFeatures {
        s_type: i32,
        p_next: *const c_void,
        descriptor_heap: u32,
        descriptor_heap_capture_replay: u32,
    }

    #[repr(C)]
    struct Vulkan14Features {
        s_type: i32,
        p_next: *const c_void,
        values: [u32; 21],
    }

    #[repr(C)]
    struct UnknownFeatures {
        s_type: i32,
        p_next: *const c_void,
    }

    #[repr(C)]
    struct LoaderFeatures {
        s_type: i32,
        p_next: *const c_void,
    }

    fn header(s_type: i32, p_next: *const c_void) -> LoaderFeatures {
        LoaderFeatures { s_type, p_next }
    }

    #[test]
    fn feature_chain_captures_known_structs_while_skipping_loaders_and_reporting_unknown() {
        assert_eq!(
            feature_size(DESCRIPTOR_HEAP),
            Some(("PHYSICAL_DEVICE_DESCRIPTOR_HEAP_FEATURES_EXT", 8))
        );
        assert_eq!(
            feature_size(DEPTH_CLAMP),
            Some(("PHYSICAL_DEVICE_DEPTH_CLAMP_CONTROL_FEATURES_EXT", 4))
        );
        assert_eq!(
            feature_size(GENERATED_COMMANDS),
            Some(("PHYSICAL_DEVICE_DEVICE_GENERATED_COMMANDS_FEATURES_EXT", 8))
        );
        assert_eq!(
            feature_size(DEVICE_ADDRESS_COMMANDS),
            Some(("PHYSICAL_DEVICE_DEVICE_ADDRESS_COMMANDS_FEATURES_KHR", 4))
        );
        assert_eq!(
            feature_size(RAY_TRACING_INVOCATION_REORDER),
            Some((
                "PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_FEATURES_EXT",
                4
            ))
        );
        assert_eq!(
            feature_size(VULKAN_1_4),
            Some(("PHYSICAL_DEVICE_VULKAN_1_4_FEATURES", 84))
        );
        assert_eq!(
            feature_size(1_000_491_000),
            Some(("PHYSICAL_DEVICE_COOPERATIVE_VECTOR_FEATURES_NV", 8))
        );
        assert_eq!(
            feature_size(1_000_699_000),
            Some(("PHYSICAL_DEVICE_COOPERATIVE_VECTOR_FEATURES_EXT", 12))
        );
        assert_eq!(
            feature_size(1_000_677_000),
            Some((
                "PHYSICAL_DEVICE_EXTERNAL_SEMAPHORE_DRM_SYNCOBJ_FEATURES_EXT",
                4
            ))
        );
        assert_eq!(
            feature_size(1_000_678_000),
            Some(("PHYSICAL_DEVICE_PRIMITIVE_RESTART_INDEX_FEATURES_EXT", 4))
        );
        assert_eq!(
            feature_size(1_000_705_000),
            Some((
                "PHYSICAL_DEVICE_SHADER_EARLY_AND_LATE_FRAGMENT_TESTS_FEATURES_EXT",
                4
            ))
        );
        assert_eq!(
            feature_size(1_000_173_000),
            Some(("PHYSICAL_DEVICE_ELAPSED_TIMER_QUERY_FEATURES_QCOM", 4))
        );
        assert_eq!(
            feature_size(1_000_231_000),
            Some(("PHYSICAL_DEVICE_SHADER_CONSTANT_DATA_FEATURES_KHR", 4))
        );
        assert_eq!(
            feature_size(1_000_233_000),
            Some(("PHYSICAL_DEVICE_SHADER_ABORT_FEATURES_KHR", 4))
        );
        assert_eq!(
            feature_size(1_000_305_000),
            Some(("PHYSICAL_DEVICE_SHADER_SPLIT_BARRIER_FEATURES_EXT", 4))
        );
        assert_eq!(
            feature_size(1_000_714_000),
            Some(("PHYSICAL_DEVICE_YCBCR_IMAGE_MIPMAPS_FEATURES_NV", 4))
        );
        assert_eq!(
            feature_size(1_000_715_000),
            Some((
                "PHYSICAL_DEVICE_VIDEO_ENCODE_DOWNSAMPLED_PICTURES_FEATURES_NV",
                4
            ))
        );
        assert_eq!(
            feature_size(1_000_717_000),
            Some((
                "PHYSICAL_DEVICE_VIDEO_ENCODE_RATE_LIMITED_QUANTIZATION_MAP_FEATURES_NV",
                4
            ))
        );
        let mut types: Vec<i32> = FEATURE_STRUCTS.iter().map(|row| row.0).collect();
        types.sort_unstable();
        types.dedup();
        assert_eq!(types.len(), FEATURE_STRUCTS.len());
        for (structure_type, name, bytes) in FEATURE_STRUCTS {
            assert!(*structure_type > 0, "{name}");
            assert!(name.starts_with("PHYSICAL_DEVICE_"), "{name}");
            assert!(bytes % 4 == 0 && *bytes > 0, "{name}");
        }

        let unknown = UnknownFeatures {
            s_type: 999_999,
            p_next: std::ptr::null(),
        };
        let loader = header(48, std::ptr::from_ref(&unknown).cast());
        let mut vk14 = Vulkan14Features {
            s_type: VULKAN_1_4,
            p_next: std::ptr::from_ref(&loader).cast(),
            values: [0; 21],
        };
        vk14.values[20] = 1;
        let descriptor_heap = DescriptorHeapFeatures {
            s_type: DESCRIPTOR_HEAP,
            p_next: std::ptr::from_ref(&vk14).cast(),
            descriptor_heap: 1,
            descriptor_heap_capture_replay: 0,
        };
        let core = vk::PhysicalDeviceFeatures {
            robust_buffer_access: vk::TRUE,
            ..Default::default()
        };
        let info = vk::DeviceCreateInfo {
            p_next: std::ptr::from_ref(&descriptor_heap).cast(),
            p_enabled_features: &core,
            ..Default::default()
        };
        let chain = FeatureChain::read(&info);
        assert_eq!(chain.unknown, vec![999_999]);
        assert!(
            crate::state::tables()
                .warnings_since(0)
                .iter()
                .any(|message| message.contains("999999"))
        );
        let core_block = &chain.blocks[0];
        assert_eq!(
            core_block.structure_type,
            vk::StructureType::PHYSICAL_DEVICE_FEATURES_2.as_raw() as u32
        );
        assert_eq!(core_block.values, read_core_values(&core));
        let captured = chain
            .blocks
            .iter()
            .find(|block| block.structure_type == DESCRIPTOR_HEAP as u32)
            .expect("descriptor heap features");
        assert_eq!(
            captured.name,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DESCRIPTOR_HEAP_FEATURES_EXT"
        );
        assert_eq!(captured.values, [1, 0]);
        let captured = chain
            .blocks
            .iter()
            .find(|block| block.structure_type == VULKAN_1_4 as u32)
            .expect("vulkan 1.4 features");
        assert_eq!(captured.values.len(), 21);
        assert_eq!(captured.values[20], 1);
        assert!(
            !chain
                .blocks
                .iter()
                .any(|block| block.structure_type == 48 || block.structure_type == 999_999)
        );
    }
}
