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

    fn descriptor_heap_block() -> DescriptorHeapFeatures {
        DescriptorHeapFeatures {
            s_type: DESCRIPTOR_HEAP,
            p_next: std::ptr::null(),
            descriptor_heap: 1,
            descriptor_heap_capture_replay: 0,
        }
    }

    #[test]
    fn descriptor_heap_features_are_recognized() {
        assert_eq!(
            feature_size(DESCRIPTOR_HEAP),
            Some(("PHYSICAL_DEVICE_DESCRIPTOR_HEAP_FEATURES_EXT", 8))
        );
        let block = descriptor_heap_block();
        let header = unsafe { &*std::ptr::from_ref(&block).cast::<Header>() };
        assert_eq!(read_values(header, 8), [1, 0]);
    }

    #[test]
    fn device_chain_captures_descriptor_heap_features() {
        let block = descriptor_heap_block();
        let info = vk::DeviceCreateInfo {
            p_next: std::ptr::from_ref(&block).cast(),
            ..Default::default()
        };
        let chain = FeatureChain::read(&info);
        assert!(chain.unknown.is_empty());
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
    }

    #[test]
    fn recent_extension_features_are_recognized() {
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
    }

    #[test]
    fn vulkan_1_4_features_capture_every_bool_without_struct_padding() {
        #[repr(C)]
        struct Vulkan14Features {
            s_type: i32,
            p_next: *const c_void,
            values: [u32; 21],
        }
        let mut block = Vulkan14Features {
            s_type: VULKAN_1_4,
            p_next: std::ptr::null(),
            values: [0; 21],
        };
        block.values[20] = 1;
        let (name, bytes) = feature_size(VULKAN_1_4).expect("Vulkan 1.4 features");
        assert_eq!(name, "PHYSICAL_DEVICE_VULKAN_1_4_FEATURES");
        assert_eq!(bytes, 84);
        let header = unsafe { &*std::ptr::from_ref(&block).cast::<Header>() };
        let values = read_values(header, bytes);
        assert_eq!(values.len(), 21);
        assert_eq!(values[20], 1);
    }

    #[test]
    fn feature_table_rows_are_aligned_and_distinct() {
        let mut types: Vec<i32> = FEATURE_STRUCTS.iter().map(|row| row.0).collect();
        types.sort_unstable();
        types.dedup();
        assert_eq!(types.len(), FEATURE_STRUCTS.len());
        for (structure_type, name, bytes) in FEATURE_STRUCTS {
            assert!(*structure_type > 0, "{name}");
            assert!(name.starts_with("PHYSICAL_DEVICE_"), "{name}");
            assert!(bytes % 4 == 0 && *bytes > 0, "{name}");
        }
    }
}
