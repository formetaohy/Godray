use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use ash::vk::{self, Handle};

use crate::ffi::DeviceNext;

const GENERIC_SLOTS: usize = 128;

const PASSTHROUGH_DEVICE_ENTRIES: &[&str] = &[
    "vkAcquireFullScreenExclusiveModeEXT",
    "vkAcquirePerformanceConfigurationINTEL",
    "vkAcquireProfilingLockKHR",
    "vkBindVideoSessionMemoryKHR",
    "vkConvertCooperativeVectorMatrixEXT",
    "vkConvertCooperativeVectorMatrixNV",
    "vkCreateBufferCollectionFUCHSIA",
    "vkCreateDescriptorPool",
    "vkCreatePipelineCache",
    "vkCreatePrivateDataSlot",
    "vkCreatePrivateDataSlotEXT",
    "vkCreateSemaphoreSciSyncPoolNV",
    "vkCreateValidationCacheEXT",
    "vkDebugMarkerSetObjectTagEXT",
    "vkDestroyBufferCollectionFUCHSIA",
    "vkDestroyPipelineCache",
    "vkDestroyPrivateDataSlot",
    "vkDestroyPrivateDataSlotEXT",
    "vkDestroySemaphoreSciSyncPoolNV",
    "vkDestroyValidationCacheEXT",
    "vkDisplayPowerControlEXT",
    "vkGetAccelerationStructureBuildSizesKHR",
    "vkGetAccelerationStructureOpaqueCaptureDescriptorDataEXT",
    "vkGetBufferCollectionPropertiesFUCHSIA",
    "vkGetBufferMemoryRequirements",
    "vkGetBufferMemoryRequirements2",
    "vkGetBufferMemoryRequirements2KHR",
    "vkGetBufferOpaqueCaptureAddress",
    "vkGetBufferOpaqueCaptureAddressKHR",
    "vkGetBufferOpaqueCaptureDescriptorDataEXT",
    "vkGetCalibratedTimestampsEXT",
    "vkGetCalibratedTimestampsKHR",
    "vkGetClusterAccelerationStructureBuildSizesNV",
    "vkGetCommandPoolMemoryConsumption",
    "vkGetCudaModuleCacheNV",
    "vkGetDataGraphPipelineAvailablePropertiesARM",
    "vkGetDataGraphPipelinePropertiesARM",
    "vkGetDataGraphPipelineSessionBindPointRequirementsARM",
    "vkGetDataGraphPipelineSessionMemoryRequirementsARM",
    "vkGetDescriptorSetHostMappingVALVE",
    "vkGetDescriptorSetLayoutHostMappingInfoVALVE",
    "vkGetDescriptorSetLayoutSupport",
    "vkGetDescriptorSetLayoutSupportKHR",
    "vkGetDeviceAccelerationStructureCompatibilityKHR",
    "vkGetDeviceBufferMemoryRequirements",
    "vkGetDeviceBufferMemoryRequirementsKHR",
    "vkGetDeviceGroupPeerMemoryFeatures",
    "vkGetDeviceGroupPeerMemoryFeaturesKHR",
    "vkGetDeviceGroupPresentCapabilitiesKHR",
    "vkGetDeviceGroupSurfacePresentModes2EXT",
    "vkGetDeviceGroupSurfacePresentModesKHR",
    "vkGetDeviceImageMemoryRequirements",
    "vkGetDeviceImageMemoryRequirementsKHR",
    "vkGetDeviceImageSparseMemoryRequirements",
    "vkGetDeviceImageSparseMemoryRequirementsKHR",
    "vkGetDeviceImageSubresourceLayout",
    "vkGetDeviceImageSubresourceLayoutKHR",
    "vkGetDeviceMemoryCommitment",
    "vkGetDeviceMemoryOpaqueCaptureAddress",
    "vkGetDeviceMemoryOpaqueCaptureAddressKHR",
    "vkGetDeviceMicromapCompatibilityEXT",
    "vkGetDeviceSubpassShadingMaxWorkgroupSizeHUAWEI",
    "vkGetDeviceTensorMemoryRequirementsARM",
    "vkGetDynamicRenderingTilePropertiesQCOM",
    "vkGetEncodedVideoSessionParametersKHR",
    "vkGetExecutionGraphPipelineScratchSizeAMDX",
    "vkGetFaultData",
    "vkGetFramebufferTilePropertiesQCOM",
    "vkGetGeneratedCommandsMemoryRequirementsEXT",
    "vkGetGeneratedCommandsMemoryRequirementsNV",
    "vkGetImageDrmFormatModifierPropertiesEXT",
    "vkGetImageMemoryRequirements",
    "vkGetImageMemoryRequirements2",
    "vkGetImageMemoryRequirements2KHR",
    "vkGetImageOpaqueCaptureDataEXT",
    "vkGetImageOpaqueCaptureDescriptorDataEXT",
    "vkGetImageSparseMemoryRequirements",
    "vkGetImageSparseMemoryRequirements2",
    "vkGetImageSparseMemoryRequirements2KHR",
    "vkGetImageSubresourceLayout",
    "vkGetImageSubresourceLayout2",
    "vkGetImageSubresourceLayout2EXT",
    "vkGetImageSubresourceLayout2KHR",
    "vkGetImageViewOpaqueCaptureDescriptorDataEXT",
    "vkGetLatencyTimingsLegacyNV",
    "vkGetMemoryFdPropertiesKHR",
    "vkGetMemoryHostPointerPropertiesEXT",
    "vkGetMemoryMetalHandlePropertiesEXT",
    "vkGetMemoryNativeBufferOHOS",
    "vkGetMemorySciBufNV",
    "vkGetMemoryWin32HandlePropertiesKHR",
    "vkGetMemoryZirconHandlePropertiesFUCHSIA",
    "vkGetMicromapBuildSizesEXT",
    "vkGetNativeBufferPropertiesOHOS",
    "vkGetPartitionedAccelerationStructuresBuildSizesNV",
    "vkGetPastPresentationTimingGOOGLE",
    "vkGetPerformanceParameterINTEL",
    "vkGetPipelineCacheData",
    "vkGetPipelineExecutableInternalRepresentationsKHR",
    "vkGetPipelineExecutablePropertiesKHR",
    "vkGetPipelineExecutableStatisticsKHR",
    "vkGetPipelineIndirectDeviceAddressNV",
    "vkGetPipelineIndirectMemoryRequirementsNV",
    "vkGetPipelinePropertiesEXT",
    "vkGetPrivateData",
    "vkGetPrivateDataEXT",
    "vkGetQueueCheckpointData2NV",
    "vkGetQueueCheckpointDataNV",
    "vkGetRayTracingShaderGroupStackSizeKHR",
    "vkGetRefreshCycleDurationGOOGLE",
    "vkGetRenderAreaGranularity",
    "vkGetRenderingAreaGranularity",
    "vkGetRenderingAreaGranularityKHR",
    "vkGetSamplerOpaqueCaptureDescriptorDataEXT",
    "vkGetScreenBufferPropertiesQNX",
    "vkGetShaderBinaryDataEXT",
    "vkGetShaderInfoAMD",
    "vkGetShaderModuleCreateInfoIdentifierEXT",
    "vkGetShaderModuleIdentifierEXT",
    "vkGetSleepStatusLegacyNV",
    "vkGetSwapchainCounterEXT",
    "vkGetSwapchainGrallocUsage2ANDROID",
    "vkGetSwapchainGrallocUsageANDROID",
    "vkGetSwapchainGrallocUsageOHOS",
    "vkGetSwapchainStatusKHR",
    "vkGetTensorMemoryRequirementsARM",
    "vkGetTensorOpaqueCaptureDataARM",
    "vkGetTensorOpaqueCaptureDescriptorDataARM",
    "vkGetTensorViewOpaqueCaptureDescriptorDataARM",
    "vkGetValidationCacheDataEXT",
    "vkGetVideoSessionMemoryRequirementsKHR",
    "vkInitializePerformanceApiINTEL",
    "vkLatencySleepLegacyNV",
    "vkMergePipelineCaches",
    "vkMergeValidationCachesEXT",
    "vkQueueBeginDebugUtilsLabelEXT",
    "vkQueueEndDebugUtilsLabelEXT",
    "vkQueueInsertDebugUtilsLabelEXT",
    "vkQueueNotifyOutOfBandLegacyNV",
    "vkQueueSetPerfHintQCOM",
    "vkQueueSetPerformanceConfigurationINTEL",
    "vkReleaseFullScreenExclusiveModeEXT",
    "vkReleasePerformanceConfigurationINTEL",
    "vkReleaseProfilingLockKHR",
    "vkReleaseSwapchainImagesEXT",
    "vkReleaseSwapchainImagesKHR",
    "vkSetBufferCollectionBufferConstraintsFUCHSIA",
    "vkSetBufferCollectionImageConstraintsFUCHSIA",
    "vkSetDebugUtilsObjectTagEXT",
    "vkSetDeviceMemoryPriorityEXT",
    "vkSetHdrMetadataEXT",
    "vkSetLatencyMarkerLegacyNV",
    "vkSetLatencySleepModeLegacyNV",
    "vkSetLocalDimmingAMD",
    "vkSetPrivateData",
    "vkSetPrivateDataEXT",
    "vkShutdownLatencyDeviceLegacyNV",
    "vkTrimCommandPool",
    "vkTrimCommandPoolKHR",
    "vkUninitializePerformanceApiINTEL",
];

macro_rules! forwarded_command {
    ($stub:ident, $name:literal, $return:ty, [$first:ident: $first_type:ty $(, $param:ident: $type:ty)*]) => {
        unsafe extern "system" fn $stub($first: $first_type $(, $param: $type)*) -> $return {
            let Some(next) = crate::coverage::resolved($name, $first.as_raw() as usize) else {
                crate::coverage::abort_unresolved($name);
            };
            let call: unsafe extern "system" fn($first_type $(, $type)*) -> $return = unsafe {
                std::mem::transmute::<unsafe extern "system" fn(), _>(next)
            };
            unsafe { call($first $(, $param)*) }
        }
    };
}

forwarded_command!(
    cmd_refresh_objects_khr,
    "vkCmdRefreshObjectsKHR",
    (),
    [
        command_buffer: vk::CommandBuffer,
        p_refresh_objects: *const c_void
    ]
);

fn typed(name: &str) -> vk::PFN_vkVoidFunction {
    match name {
        "vkCmdRefreshObjectsKHR" => entry(cmd_refresh_objects_khr as *const ()),
        _ => None,
    }
}

macro_rules! generic_forwarders {
    ($($index:literal => $stub:ident),* $(,)?) => {
        $(
            unsafe extern "system" fn $stub(
                first: usize,
                a1: usize,
                a2: usize,
                a3: usize,
                a4: usize,
                a5: usize,
                a6: usize,
                a7: usize,
                a8: usize,
                a9: usize,
                a10: usize,
                a11: usize,
                a12: usize,
                a13: usize,
                a14: usize,
                a15: usize,
            ) -> usize {
                let name = crate::coverage::unrecorded_name($index);
                let Some(next) = crate::coverage::resolved(name, first) else {
                    crate::coverage::abort_unresolved(name);
                };
                let call: unsafe extern "system" fn(
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                    usize,
                ) -> usize = unsafe { std::mem::transmute::<unsafe extern "system" fn(), _>(next) };
                unsafe {
                    call(
                        first, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13, a14, a15,
                    )
                }
            }
        )*
        fn generic(index: usize) -> vk::PFN_vkVoidFunction {
            match index {
                $($index => entry($stub as *const ()),)*
                _ => None,
            }
        }
    };
}

generic_forwarders! {
    0 => generic_0, 1 => generic_1, 2 => generic_2, 3 => generic_3,
    4 => generic_4, 5 => generic_5, 6 => generic_6, 7 => generic_7,
    8 => generic_8, 9 => generic_9, 10 => generic_10, 11 => generic_11,
    12 => generic_12, 13 => generic_13, 14 => generic_14, 15 => generic_15,
    16 => generic_16, 17 => generic_17, 18 => generic_18, 19 => generic_19,
    20 => generic_20, 21 => generic_21, 22 => generic_22, 23 => generic_23,
    24 => generic_24, 25 => generic_25, 26 => generic_26, 27 => generic_27,
    28 => generic_28, 29 => generic_29, 30 => generic_30, 31 => generic_31,
    32 => generic_32, 33 => generic_33, 34 => generic_34, 35 => generic_35,
    36 => generic_36, 37 => generic_37, 38 => generic_38, 39 => generic_39,
    40 => generic_40, 41 => generic_41, 42 => generic_42, 43 => generic_43,
    44 => generic_44, 45 => generic_45, 46 => generic_46, 47 => generic_47,
    48 => generic_48, 49 => generic_49, 50 => generic_50, 51 => generic_51,
    52 => generic_52, 53 => generic_53, 54 => generic_54, 55 => generic_55,
    56 => generic_56, 57 => generic_57, 58 => generic_58, 59 => generic_59,
    60 => generic_60, 61 => generic_61, 62 => generic_62, 63 => generic_63,
    64 => generic_64, 65 => generic_65, 66 => generic_66, 67 => generic_67,
    68 => generic_68, 69 => generic_69, 70 => generic_70, 71 => generic_71,
    72 => generic_72, 73 => generic_73, 74 => generic_74, 75 => generic_75,
    76 => generic_76, 77 => generic_77, 78 => generic_78, 79 => generic_79,
    80 => generic_80, 81 => generic_81, 82 => generic_82, 83 => generic_83,
    84 => generic_84, 85 => generic_85, 86 => generic_86, 87 => generic_87,
    88 => generic_88, 89 => generic_89, 90 => generic_90, 91 => generic_91,
    92 => generic_92, 93 => generic_93, 94 => generic_94, 95 => generic_95,
    96 => generic_96, 97 => generic_97, 98 => generic_98, 99 => generic_99,
    100 => generic_100, 101 => generic_101, 102 => generic_102, 103 => generic_103,
    104 => generic_104, 105 => generic_105, 106 => generic_106, 107 => generic_107,
    108 => generic_108, 109 => generic_109, 110 => generic_110, 111 => generic_111,
    112 => generic_112, 113 => generic_113, 114 => generic_114, 115 => generic_115,
    116 => generic_116, 117 => generic_117, 118 => generic_118, 119 => generic_119,
    120 => generic_120, 121 => generic_121, 122 => generic_122, 123 => generic_123,
    124 => generic_124, 125 => generic_125, 126 => generic_126, 127 => generic_127,
}

pub fn trap(name: &[u8]) -> vk::PFN_vkVoidFunction {
    let Ok(text) = std::str::from_utf8(name) else {
        return None;
    };
    if let Some(stub) = typed(text) {
        return Some(stub);
    }
    if !text.starts_with("vkCmd") {
        return None;
    }
    register_generic(text)
}

pub fn device_trap(name: &[u8]) -> vk::PFN_vkVoidFunction {
    let Ok(text) = std::str::from_utf8(name) else {
        return None;
    };
    if !text.starts_with("vk") {
        return None;
    }
    if PASSTHROUGH_DEVICE_ENTRIES.contains(&text) {
        return None;
    }
    if text.starts_with("vkCmd") {
        return trap(name);
    }
    register_generic(text)
}

fn register_generic(text: &str) -> vk::PFN_vkVoidFunction {
    let mut names = unrecorded_commands()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(index) = names.iter().position(|recorded| *recorded == text) {
        return generic(index);
    }
    if names.len() >= GENERIC_SLOTS {
        return None;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    names.push(leaked);
    generic(names.len() - 1)
}

fn unrecorded_commands() -> &'static Mutex<Vec<&'static str>> {
    static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    &NAMES
}

fn unrecorded_name(index: usize) -> &'static str {
    let names = unrecorded_commands()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    names[index]
}

fn next_for_handle(handle: usize) -> Option<Arc<DeviceNext>> {
    let device = vk::Device::from_raw(handle as u64);
    if let Some(next) = crate::state::device_next(device) {
        return Some(next);
    }
    let queue = vk::Queue::from_raw(handle as u64);
    if let Some(next) = crate::state::queue_next(queue) {
        return Some(next);
    }
    let command_buffer = vk::CommandBuffer::from_raw(handle as u64);
    crate::state::command_buffer_next(command_buffer)
}

pub fn resolved(name: &'static str, first: usize) -> Option<unsafe extern "system" fn()> {
    let next = next_for_handle(first)?;
    let c_name = std::ffi::CString::new(name).ok()?;
    let pointer = unsafe { (next.get_device_proc_addr)(next.device, c_name.as_ptr()) }?;
    let subject = if name.starts_with("vkCmd") {
        "recording command"
    } else {
        "device entry point"
    };
    crate::state::blocker_now(format!(
        "a {subject} {name} was called during capture, which this build cannot record, so the capture is marked unsupported"
    ));
    Some(pointer)
}

pub fn abort_unresolved(name: &str) -> ! {
    eprintln!(
        "lampas: the captured program called {name} through this layer, but its entry point cannot be resolved beneath this layer, so continuing would silently diverge; the program is terminated at the call"
    );
    std::process::abort()
}

fn entry(pointer: *const ()) -> vk::PFN_vkVoidFunction {
    Some(unsafe { std::mem::transmute::<*const (), unsafe extern "system" fn()>(pointer) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_entries_are_not_trapped_and_blocked_entries_are_registered() {
        assert!(device_trap(b"vkGetImageMemoryRequirements").is_none());
        assert!(device_trap(b"vkCreateDescriptorPool").is_none());
        assert!(device_trap(b"vkCreateDeferredOperationKHR").is_some());
        let first = device_trap(b"vkCreateDeferredOperationKHR").unwrap();
        let second = device_trap(b"vkCreateDeferredOperationKHR").unwrap();
        assert_eq!(first as usize, second as usize);
        assert!(device_trap(b"vkUnknownExampleExtensionCommand").is_some());
        assert!(device_trap(b"driver_private_entry").is_none());
        assert!(trap(b"vkGetImageMemoryRequirements").is_none());
        assert!(trap(b"vkCmdUnknownExampleCommand").is_some());
    }
}
