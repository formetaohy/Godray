use std::ffi::c_void;

use ash::vk;
use godray_model::vulkan::creation::{
    ApplicationParametersExt, DeviceMemoryOverallocationCreateInfoAmd,
    DevicePipelineBinaryInternalCacheControlKhr, DevicePrivateDataCreateInfo,
    DeviceQueueShaderCoreControlCreateInfoArm, PerformanceQueryReservationInfoKhr,
};
use godray_model::vulkan::{DeviceCreateOptions, FeatureBlock};

use crate::layer::feature_table::FEATURE_STRUCTS;

pub const STRUCTURE_HEADER_BYTES: usize = 16;
const LOADER_INSTANCE_CREATE_INFO: i32 = 47;
const LOADER_DEVICE_CREATE_INFO: i32 = 48;

pub struct FeatureChain {
    pub blocks: Vec<FeatureBlock>,
    pub unknown: Vec<u32>,
    pub device_create: DeviceCreateOptions,
}

impl FeatureChain {
    pub fn read(info: &vk::DeviceCreateInfo<'_>) -> Self {
        let mut chain = Self {
            blocks: Vec::new(),
            unknown: Vec::new(),
            device_create: DeviceCreateOptions::default(),
        };
        let mut node = info.p_next.cast::<Header>();
        while !node.is_null() {
            let header = unsafe { &*node };
            let structure_type = header.s_type;
            node = header.p_next.cast::<Header>();
            if structure_type == LOADER_INSTANCE_CREATE_INFO
                || structure_type == LOADER_DEVICE_CREATE_INFO
                || structure_type
                    == godray_model::vulkan::external_compute::STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV
                || structure_type == vk::StructureType::DEVICE_GROUP_DEVICE_CREATE_INFO.as_raw()
            {
                continue;
            }
            if std::env::var_os("GODRAY_TRACE_FEATURES").is_some() {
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
                    if read_device_create_info(structure_type, header, &mut chain.device_create) {
                        continue;
                    }
                    if let Some(name) = ignored_device_create_info(structure_type) {
                        crate::layer::state::warning_now(format!(
                            "the device creation chain carries {name}, which godray does not replay, so the replayed device is created without it"
                        ));
                    } else {
                        crate::layer::state::warning_now(format!(
                            "the device creation chain carries structure type {structure_type}, which godray does not recognize, so replay cannot rebuild the device it describes"
                        ));
                        chain.unknown.push(structure_type as u32);
                    }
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

fn read_device_create_info(
    structure_type: i32,
    header: &Header,
    options: &mut DeviceCreateOptions,
) -> bool {
    use godray_model::vulkan::creation::{
        STRUCTURE_TYPE_APPLICATION_PARAMETERS_EXT,
        STRUCTURE_TYPE_DEVICE_MEMORY_OVERALLOCATION_CREATE_INFO_AMD,
        STRUCTURE_TYPE_DEVICE_PIPELINE_BINARY_INTERNAL_CACHE_CONTROL_KHR,
        STRUCTURE_TYPE_DEVICE_PRIVATE_DATA_CREATE_INFO,
        STRUCTURE_TYPE_DEVICE_QUEUE_SHADER_CORE_CONTROL_CREATE_INFO_ARM,
        STRUCTURE_TYPE_PERFORMANCE_QUERY_RESERVATION_INFO_KHR,
    };
    match structure_type {
        STRUCTURE_TYPE_APPLICATION_PARAMETERS_EXT => {
            let info = unsafe { &*std::ptr::from_ref(header).cast::<ApplicationParametersExt>() };
            options
                .application_parameters
                .push(godray_model::vulkan::ApplicationParameter {
                    vendor_id: info.vendor_id,
                    device_id: info.device_id,
                    key: info.key,
                    value: info.value,
                });
        }
        STRUCTURE_TYPE_DEVICE_MEMORY_OVERALLOCATION_CREATE_INFO_AMD => {
            let info = unsafe {
                &*std::ptr::from_ref(header).cast::<DeviceMemoryOverallocationCreateInfoAmd>()
            };
            options.memory_overallocation_behavior = Some(info.overallocation_behavior as u32);
        }
        STRUCTURE_TYPE_DEVICE_QUEUE_SHADER_CORE_CONTROL_CREATE_INFO_ARM => {
            let info = unsafe {
                &*std::ptr::from_ref(header).cast::<DeviceQueueShaderCoreControlCreateInfoArm>()
            };
            options.shader_core_count = Some(info.shader_core_count);
        }
        STRUCTURE_TYPE_DEVICE_PRIVATE_DATA_CREATE_INFO => {
            let info =
                unsafe { &*std::ptr::from_ref(header).cast::<DevicePrivateDataCreateInfo>() };
            options.private_data_slot_request_count = Some(info.private_data_slot_request_count);
        }
        STRUCTURE_TYPE_PERFORMANCE_QUERY_RESERVATION_INFO_KHR => {
            let info = unsafe {
                &*std::ptr::from_ref(header).cast::<PerformanceQueryReservationInfoKhr>()
            };
            options.performance_query_reservation = Some(info.max_performance_queries_per_pool);
        }
        STRUCTURE_TYPE_DEVICE_PIPELINE_BINARY_INTERNAL_CACHE_CONTROL_KHR => {
            let info = unsafe {
                &*std::ptr::from_ref(header).cast::<DevicePipelineBinaryInternalCacheControlKhr>()
            };
            options.pipeline_binary_disable_internal_cache = Some(info.disable_internal_cache != 0);
        }
        _ => return false,
    }
    true
}

fn ignored_device_create_info(structure_type: i32) -> Option<&'static str> {
    Some(match structure_type {
        1_000_284_001 => "VkDeviceDeviceMemoryReportCreateInfoEXT",
        1_000_298_002 => "VkDeviceObjectReservationCreateInfo",
        1_000_298_008 => "VkFaultCallbackInfo",
        1_000_300_001 => "VkDeviceDiagnosticsConfigCreateInfoNV",
        _ => return None,
    })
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
