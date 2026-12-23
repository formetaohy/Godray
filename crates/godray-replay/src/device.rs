use std::ffi::{CStr, c_void};

use ash::vk::{self, Handle};
use godray_core::GraphicsApi;
use godray_frame::Capture;
use godray_model::capability::{
    CapabilityAction, CapabilityDiagnostic, VULKAN_CAPABILITY_RULES, VulkanCapabilityRule,
    vulkan_capability_degraded, vulkan_capability_required, vulkan_rule_by_extension,
};
use godray_model::vulkan::{DeviceQueue, FeatureBlock, Object, SHADER_CODE_TYPE_SPIRV};

use crate::error::Error;

const HEADER_BYTES: usize = 16;
const HEADER_WORDS: usize = HEADER_BYTES / 8;
const GUARD_WORDS: usize = 8;
pub(crate) const CORE_TYPE: u32 = vk::StructureType::PHYSICAL_DEVICE_FEATURES_2.as_raw() as u32;
const CORE_WORDS: usize = size_of::<vk::PhysicalDeviceFeatures>() / 4;
const PROPERTIES_2_EXTENSION: &str = "VK_KHR_get_physical_device_properties2";

#[derive(Clone)]
pub struct PhysicalDeviceChoice {
    pub name: String,
    pub kind: vk::PhysicalDeviceType,
}

fn device_rank(kind: vk::PhysicalDeviceType) -> u8 {
    match kind {
        vk::PhysicalDeviceType::DISCRETE_GPU => 4,
        vk::PhysicalDeviceType::INTEGRATED_GPU => 3,
        vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
        vk::PhysicalDeviceType::CPU => 1,
        _ => 0,
    }
}

pub fn enumerate_physical_choices(
    instance: &ash::Instance,
) -> Result<(Vec<vk::PhysicalDevice>, Vec<PhysicalDeviceChoice>), Error> {
    let devices =
        unsafe { instance.enumerate_physical_devices() }.map_err(|source| Error::Vulkan {
            call: "vkEnumeratePhysicalDevices",
            source,
        })?;
    let choices = devices
        .iter()
        .map(|device| {
            let properties = unsafe { instance.get_physical_device_properties(*device) };
            PhysicalDeviceChoice {
                name: unsafe { CStr::from_ptr(properties.device_name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned(),
                kind: properties.device_type,
            }
        })
        .collect();
    Ok((devices, choices))
}

pub fn enumerate_physical_groups(
    instance: &ash::Instance,
    physical_devices: &[vk::PhysicalDevice],
) -> Result<Vec<Vec<usize>>, Error> {
    let count = unsafe { instance.enumerate_physical_device_groups_len() }.map_err(|source| {
        Error::Vulkan {
            call: "vkEnumeratePhysicalDeviceGroups",
            source,
        }
    })?;
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut groups = vec![vk::PhysicalDeviceGroupProperties::default(); count];
    unsafe { instance.enumerate_physical_device_groups(&mut groups) }.map_err(|source| {
        Error::Vulkan {
            call: "vkEnumeratePhysicalDeviceGroups",
            source,
        }
    })?;
    let indices: std::collections::BTreeMap<usize, usize> = physical_devices
        .iter()
        .enumerate()
        .map(|(index, device)| (device.as_raw() as usize, index))
        .collect();
    Ok(groups
        .iter()
        .map(|group| {
            group
                .physical_devices_as_slice()
                .iter()
                .filter_map(|device| indices.get(&(device.as_raw() as usize)).copied())
                .collect()
        })
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceAssignment {
    pub members: Vec<usize>,
    pub primary: usize,
}

pub struct DeviceTarget {
    pub devices: Vec<Option<String>>,
    pub primary: usize,
}

pub fn assign_device_groups(
    targets: &[DeviceTarget],
    available: &[PhysicalDeviceChoice],
    groups: &[Vec<usize>],
    warnings: &mut Vec<String>,
) -> Result<Vec<DeviceAssignment>, Error> {
    if available.is_empty() {
        return Err(Error::NoPhysicalDevice);
    }
    let mut used = vec![false; available.len()];
    let mut assigned = Vec::with_capacity(targets.len());
    for (plan_index, target) in targets.iter().enumerate() {
        if target.devices.len() <= 1 {
            let device_target = target.devices.first().and_then(|name| name.as_deref());
            let physical = match device_target.and_then(|name| {
                available
                    .iter()
                    .enumerate()
                    .find(|(position, choice)| choice.name == name && !used[*position])
                    .or_else(|| {
                        available
                            .iter()
                            .enumerate()
                            .find(|(_, choice)| choice.name == name)
                    })
                    .map(|(position, _)| position)
            }) {
                Some(position) => position,
                None => available
                    .iter()
                    .enumerate()
                    .filter(|(position, _)| !used[*position])
                    .max_by_key(|(_, choice)| device_rank(choice.kind))
                    .or_else(|| {
                        available
                            .iter()
                            .enumerate()
                            .max_by_key(|(_, choice)| device_rank(choice.kind))
                    })
                    .map(|(position, _)| position)
                    .expect("godray physical device choices are not empty"),
            };
            let reused = used[physical];
            let name = available[physical].name.as_str();
            match device_target {
                Some(name_target) if available[physical].name != *name_target => {
                    warnings.push(format!(
                        "the captured device {name_target} is not available, so replay runs on {name}; rendering may differ"
                    ));
                }
                None => warnings.push(format!(
                    "capture device {plan_index} does not name a physical device, so replay runs on {name}"
                )),
                Some(_) => {}
            }
            if reused {
                warnings.push(format!(
                    "capture device {plan_index} reuses physical device {name}, which another captured device already uses; both realms share one GPU"
                ));
            }
            used[physical] = true;
            assigned.push(DeviceAssignment {
                members: vec![physical],
                primary: 0,
            });
            continue;
        }
        let count = target.devices.len();
        let names: Vec<Option<&str>> = target.devices.iter().map(Option::as_deref).collect();
        let mut candidates: Vec<&Vec<usize>> =
            groups.iter().filter(|group| group.len() == count).collect();
        if candidates.is_empty() {
            let devices = names
                .iter()
                .map(|name| name.unwrap_or("?"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Error::MissingDeviceGroup { devices });
        }
        let score = |group: &Vec<usize>| -> (usize, i64) {
            let mut matched = vec![false; group.len()];
            let mut matches = 0usize;
            for name in &names {
                if let Some(name) = name
                    && let Some((slot, _)) =
                        group.iter().copied().enumerate().find(|(slot, position)| {
                            !matched[*slot] && available[*position].name == *name
                        })
                {
                    matched[slot] = true;
                    matches += 1;
                }
            }
            let rank = group
                .iter()
                .map(|position| i64::from(device_rank(available[*position].kind)))
                .sum();
            (matches, rank)
        };
        candidates.sort_by_key(|group| std::cmp::Reverse(score(group)));
        let source = candidates[0].clone();
        let mut selected = Vec::with_capacity(count);
        let mut taken = vec![false; count];
        for name in &names {
            if let Some(target_name) = name
                && let Some((slot, physical)) =
                    source.iter().copied().enumerate().find(|(slot, physical)| {
                        !taken[*slot] && available[*physical].name == *target_name
                    })
            {
                taken[slot] = true;
                selected.push(physical);
                continue;
            }
            let slot = taken
                .iter()
                .position(|taken| !*taken)
                .expect("godray device group has an unused member");
            taken[slot] = true;
            selected.push(source[slot]);
        }
        for (position, physical) in selected.iter().copied().enumerate() {
            let name = available[physical].name.as_str();
            match names[position] {
                Some(target_name) if available[physical].name != target_name => {
                    warnings.push(format!(
                        "captured device group member {position} device {target_name} is not available, so replay runs that member on {name}; rendering may differ"
                    ));
                }
                None => warnings.push(format!(
                    "captured device group member {position} does not name a physical device, so replay runs on {name}"
                )),
                Some(_) => {}
            }
            if used[physical] {
                warnings.push(format!(
                    "captured device group member {position} reuses physical device {name}, which another captured device already uses"
                ));
            }
            used[physical] = true;
        }
        assigned.push(DeviceAssignment {
            members: selected,
            primary: target.primary.min(count.saturating_sub(1)),
        });
    }
    Ok(assigned)
}

pub fn assign_physical_devices(
    targets: &[Option<&str>],
    available: &[PhysicalDeviceChoice],
    warnings: &mut Vec<String>,
) -> Result<Vec<usize>, Error> {
    if available.is_empty() {
        return Err(Error::NoPhysicalDevice);
    }
    let mut used = vec![false; available.len()];
    let mut assigned = Vec::with_capacity(targets.len());
    for (index, target) in targets.iter().enumerate() {
        let match_index = target.and_then(|target| {
            available
                .iter()
                .enumerate()
                .find(|(position, choice)| choice.name == target && !used[*position])
                .or_else(|| {
                    available
                        .iter()
                        .enumerate()
                        .find(|(_, choice)| choice.name == target)
                })
                .map(|(position, _)| position)
        });
        let physical = match match_index {
            Some(physical) => physical,
            None => {
                let unused = available
                    .iter()
                    .enumerate()
                    .filter(|(position, _)| !used[*position])
                    .max_by_key(|(_, choice)| device_rank(choice.kind))
                    .map(|(position, _)| position);
                unused
                    .or_else(|| {
                        available
                            .iter()
                            .enumerate()
                            .max_by_key(|(_, choice)| device_rank(choice.kind))
                            .map(|(position, _)| position)
                    })
                    .expect("godray physical device choices are not empty")
            }
        };
        let reused = used[physical];
        let name = available[physical].name.as_str();
        match target {
            Some(target) if available[physical].name != *target => warnings.push(format!(
                "the captured device {target} is not available, so replay runs on {name}; rendering may differ"
            )),
            None => warnings.push(format!(
                "capture device {index} does not name a physical device, so replay runs on {name}"
            )),
            Some(_) => {}
        }
        if reused {
            warnings.push(format!(
                "capture device {index} reuses physical device {name}, which another captured device already uses; both realms share one GPU"
            ));
        }
        used[physical] = true;
        assigned.push(physical);
    }
    Ok(assigned)
}

#[derive(Clone)]
pub struct DevicePlan {
    pub device_index: usize,
    pub physical_device: u32,
    pub device_group: bool,
    pub capture_physicals: Vec<u32>,
    pub primary_position: usize,
    pub profile: Profile,
    pub queues: Vec<godray_model::vulkan::QueueInfo>,
    pub target_physical_name: Option<String>,
    pub group_target_names: Vec<Option<String>>,
    pub driver_states: Vec<godray_model::vulkan::DriverState>,
}

#[derive(Clone)]
pub struct Profile {
    instance_api_version: u32,
    device_api_version: u32,
    device_flags: u32,
    enabled_extensions: Vec<String>,
    instance_extensions: Vec<String>,
    core: Vec<u32>,
    blocks: Vec<FeatureBlock>,
    queues: Vec<DeviceQueue>,
    reserved_external_compute_queues: Option<u32>,
    used_features: Vec<String>,
    device_create: godray_model::vulkan::DeviceCreateOptions,
}

impl DevicePlan {
    pub fn of(capture: &Capture, device_index: usize) -> Result<Self, Error> {
        let device = capture.devices.get(device_index).ok_or(Error::NoDevice)?;
        let physical_device = device.physical_device;
        let device_group = !device.group_physical_devices.is_empty();
        let mut capture_physicals = if device_group {
            device.group_physical_devices.clone()
        } else {
            vec![physical_device]
        };
        let mut primary_position = capture_physicals
            .iter()
            .position(|index| *index == physical_device);
        if primary_position.is_none() {
            capture_physicals.push(physical_device);
            primary_position = Some(capture_physicals.len() - 1);
        }
        let primary_position = primary_position.expect("primary physical device was inserted");
        let group_target_names: Vec<Option<String>> = capture_physicals
            .iter()
            .map(|index| {
                capture
                    .physical_devices
                    .get(*index as usize)
                    .map(|physical| physical.name.clone())
            })
            .collect();
        let driver_states: Vec<godray_model::vulkan::DriverState> = capture_physicals
            .iter()
            .filter_map(|index| capture.driver_states.get(index).cloned())
            .collect();
        Ok(Self {
            device_index,
            physical_device,
            device_group,
            capture_physicals,
            primary_position,
            profile: Profile::of(capture, device_index)?,
            queues: capture
                .queues
                .values()
                .filter(|info| info.device as usize == device_index)
                .copied()
                .collect(),
            target_physical_name: group_target_names.get(primary_position).cloned().flatten(),
            group_target_names,
            driver_states,
        })
    }

    pub fn target(&self) -> DeviceTarget {
        DeviceTarget {
            devices: self.group_target_names.clone(),
            primary: self.primary_position,
        }
    }
}

fn replay_ignored_instance_extension(name: &str) -> bool {
    matches!(
        name,
        "VK_KHR_surface"
            | "VK_KHR_android_surface"
            | "VK_KHR_wayland_surface"
            | "VK_KHR_win32_surface"
            | "VK_KHR_xcb_surface"
            | "VK_KHR_xlib_surface"
            | "VK_MVK_macos_surface"
            | "VK_EXT_metal_surface"
            | "VK_EXT_headless_surface"
            | "VK_KHR_get_surface_capabilities2"
            | "VK_KHR_surface_maintenance1"
            | "VK_EXT_surface_maintenance1"
            | "VK_EXT_swapchain_colorspace"
            | "VK_KHR_portability_enumeration"
            | "VK_KHR_display"
            | "VK_KHR_get_display_properties2"
            | "VK_KHR_display_swapchain"
            | "VK_EXT_direct_mode_display"
            | "VK_EXT_display_surface_counter"
            | "VK_EXT_acquire_xlib_display"
            | "VK_EXT_acquire_drm_display"
            | "VK_NV_acquire_winrt_display"
            | "VK_OHOS_surface"
            | "VK_QNX_screen_surface"
            | "VK_EXT_directfb_surface"
            | "VK_MVK_ios_surface"
            | "VK_GGP_stream_descriptor_surface"
            | "VK_NN_vi_surface"
            | "VK_FUCHSIA_imagepipe_surface"
            | "VK_SEC_ubm_surface"
            | "VK_GOOGLE_surfaceless_query"
            | "VK_EXT_debug_report"
            | "VK_EXT_debug_utils"
    )
}

fn replay_ignored_device_extension(name: &str) -> bool {
    matches!(
        name,
        "VK_KHR_swapchain"
            | "VK_KHR_swapchain_maintenance1"
            | "VK_EXT_swapchain_maintenance1"
            | "VK_KHR_shared_presentable_image"
            | "VK_KHR_present_id"
            | "VK_KHR_present_id2"
            | "VK_KHR_present_wait"
            | "VK_KHR_present_wait2"
            | "VK_KHR_present_mode_fifo_latest_ready"
            | "VK_EXT_present_mode_fifo_latest_ready"
            | "VK_EXT_full_screen_exclusive"
            | "VK_EXT_display_control"
            | "VK_EXT_hdr_metadata"
            | "VK_NV_low_latency2"
            | "VK_NV_low_latency"
            | "VK_NV_present_metering"
            | "VK_GOOGLE_display_timing"
            | "VK_EXT_present_timing"
            | "VK_AMD_anti_lag"
            | "VK_EXT_astc_decode_mode"
            | "VK_EXT_multisampled_render_to_swapchain"
            | "VK_EXT_texture_compression_astc_hdr"
            | "VK_ANDROID_external_memory_android_hardware_buffer"
            | "VK_ANDROID_native_buffer"
            | "VK_GOOGLE_hdr_SMPTE_ST_2094_50_metadata"
            | "VK_GOOGLE_hdr_smpte_st_209450_metadata"
            | "VK_HUAWEI_hdr_vivid"
            | "VK_NV_private_data_base_handle"
            | "VK_EXT_external_semaphore_drm_syncobj"
            | "VK_QCOM_queue_perf_hint"
            | "VK_SEC_throttle_hint"
            | "VK_NV_internal_handle"
            | "VK_INTEL_device_info"
            | "VK_NV_present_barrier"
    )
}

fn replay_ignored_feature(structure: u32) -> Option<(&'static str, &'static str)> {
    Some(match structure {
        1_000_208_000 => ("present-timing", "VK_EXT_present_timing"),
        1_000_248_000 => ("present-wait", "VK_KHR_present_wait"),
        1_000_275_000 => ("swapchain-maintenance", "VK_KHR_swapchain_maintenance1"),
        1_000_294_001 => ("present-id", "VK_KHR_present_id"),
        1_000_361_000 => (
            "present-mode-fifo-latest-ready",
            "VK_KHR_present_mode_fifo_latest_ready",
        ),
        1_000_476_000 => ("anti-lag", "VK_AMD_anti_lag"),
        1_000_479_002 => ("present-id2", "VK_KHR_present_id2"),
        1_000_480_001 => ("present-wait2", "VK_KHR_present_wait2"),
        1_000_613_001 => ("present-metering", "VK_NV_present_metering"),
        1_000_616_000 => (
            "multisampled-render-to-swapchain",
            "VK_EXT_multisampled_render_to_swapchain",
        ),
        1_000_590_000 => ("hdr-vivid", "VK_HUAWEI_hdr_vivid"),
        1_000_718_000 => (
            "hdr-smpte-st-209450",
            "VK_GOOGLE_hdr_smpte_st_209450_metadata",
        ),
        1_000_707_000 => ("private-data-base-handle", "VK_NV_private_data_base_handle"),
        1_000_677_000 => (
            "external-semaphore-drm-syncobj",
            "VK_EXT_external_semaphore_drm_syncobj",
        ),
        1_000_302_001 => ("queue-perf-hint", "VK_QCOM_queue_perf_hint"),
        1_000_674_000 => ("throttle-hint", "VK_SEC_throttle_hint"),
        1_000_292_000 => ("present-barrier", "VK_NV_present_barrier"),
        _ => return None,
    })
}

const ASTC_HDR_FEATURES: u32 = 1_000_066_000;
const ASTC_DECODE_FEATURES: u32 = 1_000_067_001;
const ACCELERATION_STRUCTURE_FEATURES: u32 = 1_000_150_013;
const PERFORMANCE_QUERY_FEATURES: u32 = 1_000_116_000;
const PERFORMANCE_QUERY_EXTENSION: &str = "VK_KHR_performance_query";
const VULKAN12_FEATURES: u32 = 51;
const VULKAN13_FEATURES: u32 = 53;
const VULKAN14_FEATURES: u32 = 55;
const API_VERSION_1_4: u32 = (1 << 22) | (4 << 12);

#[derive(Clone, Copy)]
struct RuleFeatureLocation {
    block: u32,
    base: usize,
    width: usize,
    promoted: bool,
}

const PROMOTED_VULKAN_1_1_INSTANCE_EXTENSIONS: &[&str] = &[
    "VK_KHR_get_physical_device_properties2",
    "VK_KHR_device_group_creation",
    "VK_KHR_external_memory_capabilities",
    "VK_KHR_external_semaphore_capabilities",
    "VK_KHR_external_fence_capabilities",
];

const PROMOTED_VULKAN_1_1_DEVICE_EXTENSIONS: &[&str] = &[
    "VK_KHR_multiview",
    "VK_KHR_device_group",
    "VK_KHR_shader_draw_parameters",
    "VK_KHR_maintenance1",
    "VK_KHR_external_memory",
    "VK_KHR_external_semaphore",
    "VK_KHR_16bit_storage",
    "VK_KHR_descriptor_update_template",
    "VK_KHR_external_fence",
    "VK_KHR_maintenance2",
    "VK_KHR_variable_pointers",
    "VK_KHR_dedicated_allocation",
    "VK_KHR_storage_buffer_storage_class",
    "VK_KHR_relaxed_block_layout",
    "VK_KHR_get_memory_requirements2",
    "VK_KHR_sampler_ycbcr_conversion",
    "VK_KHR_bind_memory2",
    "VK_KHR_maintenance3",
];

const PROMOTED_VULKAN_1_2_DEVICE_EXTENSIONS: &[&str] = &[
    "VK_KHR_sampler_mirror_clamp_to_edge",
    "VK_KHR_shader_float16_int8",
    "VK_KHR_imageless_framebuffer",
    "VK_KHR_create_renderpass2",
    "VK_EXT_sampler_filter_minmax",
    "VK_KHR_image_format_list",
    "VK_EXT_descriptor_indexing",
    "VK_EXT_shader_viewport_index_layer",
    "VK_KHR_draw_indirect_count",
    "VK_KHR_shader_subgroup_extended_types",
    "VK_KHR_8bit_storage",
    "VK_KHR_shader_atomic_int64",
    "VK_KHR_driver_properties",
    "VK_KHR_shader_float_controls",
    "VK_KHR_depth_stencil_resolve",
    "VK_KHR_timeline_semaphore",
    "VK_KHR_vulkan_memory_model",
    "VK_EXT_scalar_block_layout",
    "VK_KHR_spirv_1_4",
    "VK_KHR_separate_depth_stencil_layouts",
    "VK_EXT_separate_stencil_usage",
    "VK_KHR_uniform_buffer_standard_layout",
    "VK_KHR_buffer_device_address",
    "VK_EXT_host_query_reset",
];

const PROMOTED_VULKAN_1_3_DEVICE_EXTENSIONS: &[&str] = &[
    "VK_KHR_dynamic_rendering",
    "VK_EXT_texture_compression_astc_hdr",
    "VK_EXT_inline_uniform_block",
    "VK_EXT_pipeline_creation_feedback",
    "VK_KHR_shader_terminate_invocation",
    "VK_EXT_subgroup_size_control",
    "VK_EXT_tooling_info",
    "VK_EXT_extended_dynamic_state",
    "VK_EXT_shader_demote_to_helper_invocation",
    "VK_KHR_shader_integer_dot_product",
    "VK_EXT_texel_buffer_alignment",
    "VK_KHR_shader_non_semantic_info",
    "VK_EXT_private_data",
    "VK_EXT_pipeline_creation_cache_control",
    "VK_KHR_synchronization2",
    "VK_KHR_zero_initialize_workgroup_memory",
    "VK_EXT_ycbcr_2plane_444_formats",
    "VK_EXT_image_robustness",
    "VK_KHR_copy_commands2",
    "VK_EXT_4444_formats",
    "VK_KHR_format_feature_flags2",
    "VK_EXT_extended_dynamic_state2",
    "VK_KHR_maintenance4",
];

const PROMOTED_VULKAN_1_4_DEVICE_EXTENSIONS: &[&str] = &[
    "VK_EXT_pipeline_robustness",
    "VK_KHR_push_descriptor",
    "VK_KHR_global_priority",
    "VK_KHR_dynamic_rendering_local_read",
    "VK_EXT_host_image_copy",
    "VK_KHR_map_memory2",
    "VK_KHR_shader_subgroup_rotate",
    "VK_EXT_pipeline_protected_access",
    "VK_KHR_maintenance5",
    "VK_KHR_vertex_attribute_divisor",
    "VK_KHR_load_store_op_none",
    "VK_KHR_shader_float_controls2",
    "VK_KHR_index_type_uint8",
    "VK_KHR_line_rasterization",
    "VK_KHR_shader_expect_assume",
    "VK_KHR_maintenance6",
];

fn capture_uses_multi_level_acceleration_structure(capture: &Capture) -> bool {
    let kind = godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX;
    let flag =
        godray_model::vulkan::acceleration::PIPELINE_CREATE_2_RAY_TRACING_ALLOW_MULTI_LEVEL_ACCELERATION_STRUCTURES_BIT_AMDX;
    capture.objects.iter().any(|entry| match &entry.object {
        Object::AccelerationStructure(structure) => structure.kind == kind,
        Object::RayTracingPipeline(pipeline) => pipeline.flags2 & flag != 0,
        _ => false,
    }) || capture
        .acceleration_builds
        .values()
        .any(|builds| builds.iter().any(|build| build.ty == kind))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Requirements {
    pub probe_features: bool,
    pub profile_counters: bool,
    pub logic_op: bool,
    pub depth_bounds: bool,
    pub rasterizer_discard: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FormatCapabilities {
    pub bc: bool,
    pub etc2: bool,
    pub astc_ldr: bool,
}

impl Profile {
    pub fn of(capture: &Capture, device_index: usize) -> Result<Self, Error> {
        let device = capture.devices.get(device_index).ok_or(Error::NoDevice)?;
        let instance = capture.instance.as_ref();
        let (core, blocks) = split_core(&device.enabled_features);
        let mut used_features = Vec::new();
        for entry in capture.objects.iter() {
            match &entry.object {
                Object::Shader(shader) => {
                    if let Ok(features) = godray_shader::scan_features(&shader.code) {
                        used_features.extend(features);
                    }
                }
                Object::ShaderObject(shader) if shader.code_type == SHADER_CODE_TYPE_SPIRV => {
                    let words: Vec<u32> = shader
                        .code
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|chunk| u32::from_le_bytes(*chunk))
                        .collect();
                    if let Ok(features) = godray_shader::scan_features(&words) {
                        used_features.extend(features);
                    }
                }
                _ => {}
            }
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_KHR_device_address_commands")
            && capture.uses_device_address_commands()?
        {
            used_features.push("DeviceAddressCommandsKHR".to_owned());
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_AMDX_multi_level_acceleration_structure")
            && capture_uses_multi_level_acceleration_structure(capture)
        {
            used_features.push("RayTracingMultiLevelAccelerationStructureAMDX".to_owned());
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_EXT_primitive_restart_index")
            && capture.uses_primitive_restart_index()?
        {
            used_features.push("PrimitiveRestartIndex".to_owned());
        }
        if device.enabled_extensions.iter().any(|name| {
            name == "VK_KHR_depth_clamp_zero_one" || name == "VK_EXT_depth_clamp_zero_one"
        }) && capture.uses_depth_clamp_zero_one()?
        {
            used_features.push("DepthClampZeroOne".to_owned());
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_EXT_primitive_topology_list_restart")
        {
            let (list, patch) = capture.uses_primitive_topology_list_restart()?;
            if list {
                used_features.push("PrimitiveTopologyListRestart".to_owned());
            }
            if patch {
                used_features.push("PrimitiveTopologyPatchListRestart".to_owned());
            }
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_VALVE_buffer_device_address_allocation_alignment")
            && capture.objects.iter().any(|entry| {
                matches!(
                    &entry.object,
                    Object::Buffer(buffer) if buffer.device_address_alignment.is_some()
                ) || matches!(
                    &entry.object,
                    Object::Memory(memory) if memory.device_address_alignment.is_some()
                )
            })
        {
            used_features.push("BufferDeviceAddressAllocationAlignmentVALVE".to_owned());
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_ARM_tensor_controls")
            && capture.uses_tensor_controls()
        {
            used_features.push("TensorControlsARM".to_owned());
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_KHR_video_encode_feedback2")
            && capture.uses_video_encode_feedback2()
        {
            used_features.push("VideoEncodeFeedback2KHR".to_owned());
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_NV_video_encode_rate_limited_quantization_map")
            && capture.uses_video_encode_rate_limited_quantization_map()?
        {
            used_features.push("VideoEncodeRateLimitedQuantizationMapNV".to_owned());
        }
        if device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_ARM_performance_counters_by_region")
            && capture.uses_render_pass_performance_counters()?
        {
            used_features.push("PerformanceCountersByRegionARM".to_owned());
        }
        used_features.sort();
        used_features.dedup();
        let mut profile = Self {
            instance_api_version: instance
                .map(|instance| instance.api_version)
                .unwrap_or(device.api_version),
            device_api_version: device.api_version,
            device_flags: device.flags,
            enabled_extensions: device.enabled_extensions.clone(),
            instance_extensions: instance
                .map(|instance| instance.enabled_extensions.clone())
                .unwrap_or_default(),
            core,
            blocks,
            queues: device.queue_families.clone(),
            reserved_external_compute_queues: device.reserved_external_compute_queues,
            used_features,
            device_create: device.device_create.clone(),
        };
        profile
            .enabled_extensions
            .retain(|name| !replay_ignored_device_extension(name));
        profile
            .instance_extensions
            .retain(|name| !replay_ignored_instance_extension(name));
        profile.normalize();
        Ok(profile)
    }

    fn normalize(&mut self) {
        self.promote_vulkan11();
        self.promote_vulkan12();
        self.promote_vulkan13();
        self.promote_vulkan14();
        self.adopt_feature_bits(
            vk::API_VERSION_1_2,
            VULKAN12_FEATURES,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES",
            &[
                ("VK_KHR_sampler_mirror_clamp_to_edge", &[0]),
                ("VK_KHR_draw_indirect_count", &[1]),
                ("VK_EXT_descriptor_indexing", &[9]),
                ("VK_EXT_sampler_filter_minmax", &[30]),
                ("VK_EXT_shader_viewport_index_layer", &[44, 45]),
            ],
        );
        self.adopt_feature_bits(
            API_VERSION_1_4,
            VULKAN14_FEATURES,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_4_FEATURES",
            &[("VK_KHR_push_descriptor", &[20])],
        );
        self.promote_extensions();
    }

    fn adopt_feature_bits(
        &mut self,
        min_api_version: u32,
        target_type: u32,
        target_name: &'static str,
        extensions: &[(&str, &[usize])],
    ) {
        if self.device_api_version < min_api_version {
            return;
        }
        let mut bits: Vec<usize> = Vec::new();
        for (extension, indices) in extensions {
            if self.enabled_extensions.iter().any(|name| name == extension) {
                for index in *indices {
                    if !bits.contains(index) {
                        bits.push(*index);
                    }
                }
            }
        }
        if bits.is_empty() {
            return;
        }
        let index = match self
            .blocks
            .iter()
            .position(|block| block.structure_type == target_type)
        {
            Some(index) => index,
            None => {
                self.blocks
                    .push(FeatureBlock::of(target_type, target_name, Vec::new()));
                self.blocks.len() - 1
            }
        };
        let block = &mut self.blocks[index];
        let length = block
            .values
            .len()
            .max(bits.iter().map(|bit| bit + 1).max().unwrap_or(0));
        block.values.resize(length, 0);
        for bit in bits {
            block.values[bit] = 1;
        }
    }

    fn promote_vulkan11(&mut self) {
        const VULKAN11_FEATURES: u32 = 49;
        const SPANS: [(u32, usize, usize); 5] = [
            (1_000_083_000, 0, 4),
            (1_000_053_001, 4, 3),
            (1_000_120_000, 7, 2),
            (1_000_156_004, 10, 1),
            (1_000_063_000, 11, 1),
        ];
        self.promote_feature_blocks(
            VULKAN11_FEATURES,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES",
            vk::API_VERSION_1_1,
            &SPANS,
        );
    }

    fn promote_vulkan12(&mut self) {
        const VULKAN12: u32 = VULKAN12_FEATURES;
        macro_rules! word {
            ($member:ident) => {
                (std::mem::offset_of!(vk::PhysicalDeviceVulkan12Features<'static>, $member)
                    - HEADER_BYTES)
                    / 4
            };
        }
        let spans: [(u32, usize, usize); 14] = [
            (
                vk::StructureType::PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES_EXT.as_raw()
                    as u32,
                word!(buffer_device_address),
                word!(vulkan_memory_model),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_8BIT_STORAGE_FEATURES.as_raw() as u32,
                word!(storage_buffer8_bit_access),
                word!(shader_buffer_int64_atomics),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_SHADER_ATOMIC_INT64_FEATURES.as_raw() as u32,
                word!(shader_buffer_int64_atomics),
                word!(shader_float16),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES.as_raw() as u32,
                word!(shader_float16),
                word!(descriptor_indexing),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_DESCRIPTOR_INDEXING_FEATURES.as_raw() as u32,
                word!(shader_input_attachment_array_dynamic_indexing),
                word!(sampler_filter_minmax),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_SCALAR_BLOCK_LAYOUT_FEATURES.as_raw() as u32,
                word!(scalar_block_layout),
                word!(imageless_framebuffer),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_IMAGELESS_FRAMEBUFFER_FEATURES.as_raw() as u32,
                word!(imageless_framebuffer),
                word!(uniform_buffer_standard_layout),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_UNIFORM_BUFFER_STANDARD_LAYOUT_FEATURES.as_raw()
                    as u32,
                word!(uniform_buffer_standard_layout),
                word!(shader_subgroup_extended_types),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_SHADER_SUBGROUP_EXTENDED_TYPES_FEATURES.as_raw()
                    as u32,
                word!(shader_subgroup_extended_types),
                word!(separate_depth_stencil_layouts),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_SEPARATE_DEPTH_STENCIL_LAYOUTS_FEATURES.as_raw()
                    as u32,
                word!(separate_depth_stencil_layouts),
                word!(host_query_reset),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_HOST_QUERY_RESET_FEATURES.as_raw() as u32,
                word!(host_query_reset),
                word!(timeline_semaphore),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES.as_raw() as u32,
                word!(timeline_semaphore),
                word!(buffer_device_address),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES_KHR.as_raw()
                    as u32,
                word!(buffer_device_address),
                word!(vulkan_memory_model),
            ),
            (
                vk::StructureType::PHYSICAL_DEVICE_VULKAN_MEMORY_MODEL_FEATURES.as_raw() as u32,
                word!(vulkan_memory_model),
                word!(shader_output_viewport_index),
            ),
        ];
        let existing = self
            .blocks
            .iter()
            .position(|block| block.structure_type == VULKAN12);
        let mut promotions: Vec<(usize, usize, Vec<u32>)> = Vec::new();
        let mut removals: Vec<usize> = Vec::new();
        for (index, block) in self.blocks.iter().enumerate() {
            if Some(index) == existing {
                continue;
            }
            let Some((_, start, end)) = spans
                .iter()
                .find(|(kind, _, _)| *kind == block.structure_type)
            else {
                continue;
            };
            let width = end - start;
            let mut values = vec![0u32; width];
            for (word, value) in block.values.iter().enumerate().take(width) {
                values[word] = *value;
            }
            promotions.push((*start, width, values));
            removals.push(index);
        }
        if promotions.is_empty() {
            return;
        }
        let vulkan12_index = match existing {
            Some(index) => index,
            None if self.device_api_version >= vk::API_VERSION_1_2 => {
                self.blocks.push(FeatureBlock::of(
                    VULKAN12,
                    "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES",
                    Vec::new(),
                ));
                self.blocks.len() - 1
            }
            None => return,
        };
        let block = &mut self.blocks[vulkan12_index];
        for (start, width, values) in &promotions {
            let needed = start + width;
            block.values.resize(block.values.len().max(needed), 0);
            for (word, value) in values.iter().enumerate() {
                if *value != 0 {
                    block.values[start + word] = *value;
                }
            }
        }
        for index in removals.into_iter().rev() {
            self.blocks.remove(index);
        }
    }

    fn promote_vulkan13(&mut self) {
        const SPANS: [(u32, usize, usize); 13] = [
            (1_000_335_000, 0, 1),
            (1_000_138_000, 1, 2),
            (1_000_297_000, 3, 1),
            (1_000_295_000, 4, 1),
            (1_000_276_000, 5, 1),
            (1_000_215_000, 6, 1),
            (1_000_225_002, 7, 2),
            (1_000_314_007, 9, 1),
            (1_000_066_000, 10, 1),
            (1_000_325_000, 11, 1),
            (1_000_044_003, 12, 1),
            (1_000_280_000, 13, 1),
            (1_000_413_000, 14, 1),
        ];
        self.promote_feature_blocks(
            VULKAN13_FEATURES,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES",
            vk::API_VERSION_1_3,
            &SPANS,
        );
    }

    fn promote_vulkan14(&mut self) {
        const SPANS: [(u32, usize, usize); 13] = [
            (1_000_388_000, 0, 1),
            (1_000_416_000, 1, 2),
            (1_000_528_000, 3, 1),
            (1_000_544_000, 4, 1),
            (1_000_259_000, 5, 6),
            (1_000_190_002, 11, 2),
            (1_000_265_000, 13, 1),
            (1_000_232_000, 14, 1),
            (1_000_470_000, 15, 1),
            (1_000_545_000, 16, 1),
            (1_000_466_000, 17, 1),
            (1_000_068_001, 18, 1),
            (1_000_270_000, 19, 1),
        ];
        self.promote_feature_blocks(
            VULKAN14_FEATURES,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_4_FEATURES",
            API_VERSION_1_4,
            &SPANS,
        );
    }

    fn promote_feature_blocks(
        &mut self,
        target_type: u32,
        target_name: &'static str,
        min_api_version: u32,
        spans: &[(u32, usize, usize)],
    ) {
        let existing = self
            .blocks
            .iter()
            .position(|block| block.structure_type == target_type);
        let mut promotions: Vec<(usize, usize, Vec<u32>)> = Vec::new();
        let mut removals: Vec<usize> = Vec::new();
        for (index, block) in self.blocks.iter().enumerate() {
            if Some(index) == existing {
                continue;
            }
            let Some((_, start, width)) = spans
                .iter()
                .find(|(kind, _, _)| *kind == block.structure_type)
            else {
                continue;
            };
            let mut values = vec![0u32; *width];
            for (word, value) in block.values.iter().enumerate().take(*width) {
                values[word] = *value;
            }
            promotions.push((*start, *width, values));
            removals.push(index);
        }
        if promotions.is_empty() {
            return;
        }
        let target_index = match existing {
            Some(index) => index,
            None if self.device_api_version >= min_api_version => {
                self.blocks
                    .push(FeatureBlock::of(target_type, target_name, Vec::new()));
                self.blocks.len() - 1
            }
            None => return,
        };
        let block = &mut self.blocks[target_index];
        for (start, width, values) in &promotions {
            let needed = start + width;
            block.values.resize(block.values.len().max(needed), 0);
            for (word, value) in values.iter().enumerate() {
                if *value != 0 {
                    block.values[start + word] = *value;
                }
            }
        }
        for index in removals.into_iter().rev() {
            self.blocks.remove(index);
        }
    }

    fn promote_extensions(&mut self) {
        for (version, extensions) in [
            (vk::API_VERSION_1_1, PROMOTED_VULKAN_1_1_DEVICE_EXTENSIONS),
            (vk::API_VERSION_1_2, PROMOTED_VULKAN_1_2_DEVICE_EXTENSIONS),
            (vk::API_VERSION_1_3, PROMOTED_VULKAN_1_3_DEVICE_EXTENSIONS),
            (API_VERSION_1_4, PROMOTED_VULKAN_1_4_DEVICE_EXTENSIONS),
        ] {
            if self.device_api_version >= version {
                self.enabled_extensions
                    .retain(|name| !extensions.contains(&name.as_str()));
            }
        }
        if self.instance_api_version >= vk::API_VERSION_1_1 {
            self.instance_extensions
                .retain(|name| !PROMOTED_VULKAN_1_1_INSTANCE_EXTENSIONS.contains(&name.as_str()));
        }
    }

    pub fn shared(capture: &Capture) -> Result<Self, Error> {
        let mut profile = Self::of(capture, 0)?;
        let mut device_api_version = profile.device_api_version;
        for device in capture.devices.iter().skip(1) {
            device_api_version = device_api_version.max(device.api_version);
        }
        if capture.instance.is_none() {
            profile.instance_api_version = profile.instance_api_version.max(device_api_version);
        }
        Ok(profile)
    }

    pub fn require_probe_features(&mut self) {
        self.adopt_buffer_device_address();
        self.core.resize(CORE_WORDS, 0);
        let shader_int64 = std::mem::offset_of!(vk::PhysicalDeviceFeatures, shader_int64) / 4;
        self.core[shader_int64] = 1;
        self.normalize();
    }

    pub fn require_pipeline_statistics_query(&mut self) {
        self.core.resize(CORE_WORDS, 0);
        let pipeline_statistics =
            std::mem::offset_of!(vk::PhysicalDeviceFeatures, pipeline_statistics_query) / 4;
        self.core[pipeline_statistics] = 1;
    }

    pub fn require_logic_op(&mut self) {
        self.require_core_feature(std::mem::offset_of!(vk::PhysicalDeviceFeatures, logic_op) / 4);
    }

    pub fn require_depth_bounds(&mut self) {
        self.require_core_feature(
            std::mem::offset_of!(vk::PhysicalDeviceFeatures, depth_bounds) / 4,
        );
    }

    pub fn require_dynamic_rasterizer_discard(&mut self) {
        if self.device_api_version >= vk::API_VERSION_1_3 {
            return;
        }
        const EXTENSION: &str = "VK_EXT_extended_dynamic_state2";
        if !self.enabled_extensions.iter().any(|name| name == EXTENSION) {
            self.enabled_extensions.push(EXTENSION.to_owned());
        }
        let structure = vk::StructureType::PHYSICAL_DEVICE_EXTENDED_DYNAMIC_STATE_2_FEATURES_EXT
            .as_raw() as u32;
        if let Some(block) = self
            .blocks
            .iter_mut()
            .find(|block| block.structure_type == structure)
        {
            block.values.resize(block.values.len().max(3), 0);
            block.values[0] = 1;
        } else {
            self.blocks.push(FeatureBlock::of(
                structure,
                "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTENDED_DYNAMIC_STATE_2_FEATURES_EXT",
                vec![1, 0, 0],
            ));
        }
        self.normalize();
    }

    fn require_core_feature(&mut self, field: usize) {
        self.core.resize(CORE_WORDS, 0);
        self.core[field] = 1;
    }

    fn degrade(
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
        diagnostic: CapabilityDiagnostic,
    ) {
        warnings.push(diagnostic.message.clone());
        diagnostics.push(diagnostic);
    }

    fn rule_used_by_shader(&self, rule: &godray_model::capability::VulkanCapabilityRule) -> bool {
        rule.uses_any(&self.used_features)
    }

    fn capability_unavailable(
        &self,
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
        rule: &godray_model::capability::VulkanCapabilityRule,
    ) {
        let diagnostic = if rule.action == CapabilityAction::RequireSupport
            && self.rule_used_by_shader(rule)
        {
            vulkan_capability_required(
                rule,
                format!(
                    "the replay device does not support {}, which the captured shaders require, and replay cannot lower those shaders",
                    rule.extension
                ),
            )
        } else {
            vulkan_capability_degraded(rule, rule.message)
        };
        Self::degrade(warnings, diagnostics, diagnostic);
    }

    fn rule_location(&self, rule: &VulkanCapabilityRule) -> RuleFeatureLocation {
        if self.device_api_version >= API_VERSION_1_4 {
            match rule.extension {
                "VK_KHR_shader_subgroup_rotate" => {
                    return RuleFeatureLocation {
                        block: VULKAN14_FEATURES,
                        base: 1,
                        width: 2,
                        promoted: true,
                    };
                }
                "VK_KHR_shader_expect_assume" => {
                    return RuleFeatureLocation {
                        block: VULKAN14_FEATURES,
                        base: 4,
                        width: 1,
                        promoted: true,
                    };
                }
                _ => {}
            }
        }
        RuleFeatureLocation {
            block: u32::try_from(rule.feature_structure).unwrap_or(u32::MAX),
            base: 0,
            width: 0,
            promoted: false,
        }
    }

    fn rule_needed(&self, rule: &VulkanCapabilityRule) -> bool {
        if self
            .enabled_extensions
            .iter()
            .any(|name| rule.matches_extension(name))
        {
            return true;
        }
        let location = self.rule_location(rule);
        self.blocks.iter().any(|block| {
            block.structure_type == location.block
                && (!location.promoted
                    || block
                        .values
                        .iter()
                        .skip(location.base)
                        .take(location.width)
                        .any(|value| *value != 0))
        })
    }

    fn clear_rule_feature_bits(&mut self, rule: &VulkanCapabilityRule) {
        let location = self.rule_location(rule);
        if location.promoted {
            for block in self
                .blocks
                .iter_mut()
                .filter(|block| block.structure_type == location.block)
            {
                for value in block
                    .values
                    .iter_mut()
                    .skip(location.base)
                    .take(location.width)
                {
                    *value = 0;
                }
            }
        } else {
            self.blocks
                .retain(|block| block.structure_type != location.block);
        }
    }

    fn settle_supported_features(
        &mut self,
        supported: &[(u32, Vec<u32>)],
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
    ) {
        struct RuleState {
            rule: &'static VulkanCapabilityRule,
            structure: u32,
            base: usize,
            promoted: bool,
            width: usize,
            captured: Vec<u32>,
            device: Vec<u32>,
        }
        let mut states: Vec<RuleState> = Vec::new();
        for rule in VULKAN_CAPABILITY_RULES {
            let location = self.rule_location(rule);
            let Some(block) = self
                .blocks
                .iter()
                .find(|block| block.structure_type == location.block)
            else {
                continue;
            };
            let captured = if location.promoted {
                let slice = block
                    .values
                    .iter()
                    .skip(location.base)
                    .take(location.width)
                    .copied()
                    .collect::<Vec<_>>();
                if !slice.iter().any(|value| *value != 0) {
                    continue;
                }
                slice
            } else {
                if !block.values.iter().any(|value| *value != 0) {
                    continue;
                }
                block.values.clone()
            };
            let width = captured.len();
            let device = supported
                .iter()
                .find(|(queried, _)| *queried == location.block)
                .map(|(_, values)| {
                    if location.promoted {
                        values
                            .iter()
                            .skip(location.base)
                            .take(location.width)
                            .copied()
                            .collect()
                    } else {
                        values.clone()
                    }
                })
                .unwrap_or_default();
            states.push(RuleState {
                rule,
                structure: location.block,
                base: location.base,
                promoted: location.promoted,
                width,
                captured,
                device,
            });
        }
        let field_available = |state: &RuleState, field: u32| -> bool {
            let index = field as usize;
            state.captured.get(index).copied().unwrap_or(0) != 0
                && state.device.get(index).copied().unwrap_or(0) != 0
        };
        let mandatory_satisfied = |state: &RuleState| -> bool {
            state
                .rule
                .requirements
                .iter()
                .filter(|requirement| {
                    self.used_features
                        .iter()
                        .any(|feature| feature == requirement.capability)
                })
                .all(|requirement| requirement.satisfied(|field| field_available(state, field)))
        };
        let fully_supported = |state: &RuleState| -> bool {
            state.captured.iter().enumerate().all(|(index, value)| {
                *value == 0 || state.device.get(index).copied().unwrap_or(0) != 0
            })
        };
        fn capability_available(
            extension: &str,
            states: &[RuleState],
            enabled: &[String],
            mandatory_satisfied: &impl Fn(&RuleState) -> bool,
            fully_supported: &impl Fn(&RuleState) -> bool,
        ) -> bool {
            let Some(rule) = vulkan_rule_by_extension(extension) else {
                return enabled.iter().any(|name| name == extension);
            };
            let state = states
                .iter()
                .find(|state| state.rule.extension == rule.extension);
            if state.is_none() && !enabled.iter().any(|name| rule.matches_extension(name)) {
                return false;
            }
            if let Some(state) = state {
                let available = if state.rule.action == CapabilityAction::RequireSupport {
                    mandatory_satisfied(state)
                } else {
                    fully_supported(state)
                };
                if !available {
                    return false;
                }
            }
            rule.requires.iter().all(|dependency| {
                capability_available(
                    dependency,
                    states,
                    enabled,
                    mandatory_satisfied,
                    fully_supported,
                )
            })
        }
        enum Decision {
            Keep,
            Clear,
            Drop,
        }
        let decisions: Vec<(
            &'static godray_model::capability::VulkanCapabilityRule,
            Decision,
        )> = states
            .iter()
            .map(|state| {
                let rule = state.rule;
                let available = capability_available(
                    rule.extension,
                    &states,
                    &self.enabled_extensions,
                    &mandatory_satisfied,
                    &fully_supported,
                );
                let decision = if !available {
                    Decision::Drop
                } else if rule.action == CapabilityAction::RequireSupport && !fully_supported(state)
                {
                    if mandatory_satisfied(state)
                        && state.captured.iter().enumerate().any(|(index, value)| {
                            *value != 0 && field_available(state, index as u32)
                        })
                    {
                        Decision::Clear
                    } else {
                        Decision::Drop
                    }
                } else {
                    Decision::Keep
                };
                (rule, decision)
            })
            .collect();
        for (rule, decision) in decisions {
            let location = self.rule_location(rule);
            let structure = location.block;
            match decision {
                Decision::Keep => {}
                Decision::Clear => {
                    let Some(state) = states.iter().find(|state| state.structure == structure)
                    else {
                        continue;
                    };
                    if let Some(block) = self
                        .blocks
                        .iter_mut()
                        .find(|block| block.structure_type == structure)
                    {
                        if state.promoted {
                            for offset in 0..state.width {
                                let index = state.base + offset;
                                if let Some(value) = block.values.get_mut(index)
                                    && *value != 0
                                    && state.device.get(offset).copied().unwrap_or(0) == 0
                                {
                                    *value = 0;
                                }
                            }
                        } else {
                            for (index, value) in block.values.iter_mut().enumerate() {
                                if *value != 0 && state.device.get(index).copied().unwrap_or(0) == 0
                                {
                                    *value = 0;
                                }
                            }
                        }
                    }
                    let message = format!(
                        "the replay device does not support every captured {} feature, so replay clears the captured feature bits that the captured shaders do not use",
                        rule.extension
                    );
                    Self::degrade(
                        warnings,
                        diagnostics,
                        vulkan_capability_degraded(rule, message),
                    );
                }
                Decision::Drop => {
                    self.enabled_extensions
                        .retain(|name| !rule.matches_extension(name));
                    self.clear_rule_feature_bits(rule);
                    self.capability_unavailable(warnings, diagnostics, rule);
                    if rule.extension == "VK_KHR_internally_synchronized_queues" {
                        self.clear_internally_synchronized_queues();
                    }
                }
            }
        }
    }

    fn drop_ignored_presentation_features(
        &mut self,
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
    ) {
        self.enabled_extensions
            .retain(|name| !replay_ignored_device_extension(name));
        let mut active = Vec::new();
        for block in &self.blocks {
            if let Some((capability, extension)) = replay_ignored_feature(block.structure_type)
                && block.values.iter().any(|value| *value != 0)
                && !active.contains(&(capability, extension))
            {
                active.push((capability, extension));
            }
        }
        self.blocks
            .retain(|block| replay_ignored_feature(block.structure_type).is_none());
        for (capability, extension) in active {
            let message = format!(
                "the replay device does not enable {extension} during replay, so replay drops its captured features that do not affect replay"
            );
            Self::degrade(
                warnings,
                diagnostics,
                CapabilityDiagnostic::degraded(
                    godray_core::GraphicsApi::Vulkan,
                    capability,
                    extension,
                    godray_model::capability::CapabilityAction::ClearFeature,
                    message,
                ),
            );
        }
    }

    pub fn relax_extensions(
        &mut self,
        available: &[String],
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
    ) {
        self.drop_ignored_presentation_features(warnings, diagnostics);
        let available_extension = |name: &str| available.iter().any(|candidate| candidate == name);
        if self
            .enabled_extensions
            .iter()
            .any(|name| name == PERFORMANCE_QUERY_EXTENSION)
            && !available_extension(PERFORMANCE_QUERY_EXTENSION)
        {
            self.enabled_extensions
                .retain(|name| name != PERFORMANCE_QUERY_EXTENSION);
            self.blocks
                .retain(|block| block.structure_type != PERFORMANCE_QUERY_FEATURES);
            let message = "the replay device does not support VK_KHR_performance_query, so replay skips performance query pools and their commands while profile --counters still reports the captured counter results".to_owned();
            Self::degrade(
                warnings,
                diagnostics,
                CapabilityDiagnostic::degraded(
                    GraphicsApi::Vulkan,
                    "performance-query",
                    PERFORMANCE_QUERY_EXTENSION,
                    CapabilityAction::SkipQueries,
                    message,
                ),
            );
        }
        for rule in VULKAN_CAPABILITY_RULES {
            if !self.rule_needed(rule) {
                continue;
            }
            let location = self.rule_location(rule);
            if location.promoted && self.device_api_version >= API_VERSION_1_4 {
                continue;
            }
            let available_rule = rule.extension_candidates().any(&available_extension)
                && rule.requires.iter().all(|dependency| {
                    vulkan_rule_by_extension(dependency).map_or_else(
                        || available_extension(dependency),
                        |dependency| dependency.extension_candidates().any(&available_extension),
                    )
                });
            if available_rule {
                continue;
            }
            self.enabled_extensions
                .retain(|name| !rule.matches_extension(name));
            self.clear_rule_feature_bits(rule);
            self.capability_unavailable(warnings, diagnostics, rule);
            if rule.extension == "VK_KHR_internally_synchronized_queues" {
                self.clear_internally_synchronized_queues();
            }
        }
        if self
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_KHR_device_fault")
            && !available_extension("VK_KHR_device_fault")
        {
            self.enabled_extensions
                .retain(|name| name != "VK_KHR_device_fault");
            self.blocks
                .retain(|block| block.structure_type != 1_000_573_000);
            let message = "the replay device does not support VK_KHR_device_fault, so replay drops captured device fault reporting".to_owned();
            Self::degrade(
                warnings,
                diagnostics,
                CapabilityDiagnostic::degraded(
                    GraphicsApi::Vulkan,
                    "device-fault",
                    "VK_KHR_device_fault",
                    CapabilityAction::ClearFeature,
                    message,
                ),
            );
        }
    }

    pub fn relax_features(
        &mut self,
        entry: &ash::Entry,
        instance: &ash::Instance,
        physical: vk::PhysicalDevice,
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
    ) -> Result<(), Error> {
        self.blocks.retain(|block| {
            block.structure_type != ASTC_HDR_FEATURES
                && block.structure_type != ASTC_DECODE_FEATURES
        });
        let etc2 = std::mem::offset_of!(vk::PhysicalDeviceFeatures, texture_compression_etc2) / 4;
        let astc =
            std::mem::offset_of!(vk::PhysicalDeviceFeatures, texture_compression_astc_ldr) / 4;
        let bc = std::mem::offset_of!(vk::PhysicalDeviceFeatures, texture_compression_bc) / 4;
        let host_commands = (std::mem::offset_of!(
            vk::PhysicalDeviceAccelerationStructureFeaturesKHR<'static>,
            acceleration_structure_host_commands
        ) - HEADER_BYTES)
            / 4;
        let compression = [
            (bc, "textureCompressionBC", "texture-compression-bc"),
            (etc2, "textureCompressionETC2", "texture-compression-etc2"),
            (
                astc,
                "textureCompressionASTC_LDR",
                "texture-compression-astc-ldr",
            ),
        ];
        if let FeatureQuery::Core = self.feature_query() {
            let supported = unsafe { instance.get_physical_device_features(physical) };
            let base = std::ptr::from_ref(&supported).cast::<u32>();
            let words = unsafe {
                std::slice::from_raw_parts(base, size_of::<vk::PhysicalDeviceFeatures>() / 4)
            };
            for (field, label, capability) in compression {
                if self.core.get(field).copied().unwrap_or(0) != 0
                    && words.get(field).copied().unwrap_or(0) == 0
                {
                    self.core[field] = 0;
                    let message = format!(
                        "the replay device does not support {label}, so replay decodes affected compressed images into uncompressed formats"
                    );
                    Self::degrade(
                        warnings,
                        diagnostics,
                        CapabilityDiagnostic::degraded(
                            GraphicsApi::Vulkan,
                            capability,
                            label,
                            CapabilityAction::ClearFeature,
                            message,
                        ),
                    );
                }
            }
            for rule in VULKAN_CAPABILITY_RULES {
                let feature_structure = u32::try_from(rule.feature_structure).unwrap_or(u32::MAX);
                let needed = self
                    .enabled_extensions
                    .iter()
                    .any(|name| rule.matches_extension(name))
                    || self
                        .blocks
                        .iter()
                        .any(|block| block.structure_type == feature_structure);
                if needed {
                    self.enabled_extensions
                        .retain(|name| !rule.matches_extension(name));
                    self.blocks
                        .retain(|block| block.structure_type != feature_structure);
                    self.capability_unavailable(warnings, diagnostics, rule);
                    if rule.extension == "VK_KHR_internally_synchronized_queues" {
                        self.clear_internally_synchronized_queues();
                    }
                }
            }
            return Ok(());
        }
        let mut blocks = Vec::with_capacity(self.blocks.len() + 1);
        blocks.push(FeatureBlock::of(
            CORE_TYPE,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2",
            self.core.clone(),
        ));
        blocks.extend(self.blocks.iter().cloned());
        let mut chain = FeatureChain::build(&blocks);
        let head = chain.features2_head();
        if let FeatureQuery::Extension = self.feature_query() {
            let loader = ash::khr::get_physical_device_properties2::Instance::new(entry, instance);
            unsafe { loader.get_physical_device_features2(physical, &mut *head) };
        } else {
            unsafe { instance.get_physical_device_features2(physical, &mut *head) };
        }
        let supported_core = chain.values(0).to_vec();
        let queried_features: Vec<(u32, Vec<u32>)> = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| (block.structure_type, chain.values(index + 1).to_vec()))
            .collect();
        for (field, label, capability) in compression {
            if self.core.get(field).copied().unwrap_or(0) != 0
                && supported_core.get(field).copied().unwrap_or(0) == 0
            {
                self.core[field] = 0;
                let message = format!(
                    "the replay device does not support {label}, so replay decodes affected compressed images into uncompressed formats"
                );
                Self::degrade(
                    warnings,
                    diagnostics,
                    CapabilityDiagnostic::degraded(
                        GraphicsApi::Vulkan,
                        capability,
                        label,
                        CapabilityAction::ClearFeature,
                        message,
                    ),
                );
            }
        }
        if let Some(position) = self
            .blocks
            .iter()
            .position(|block| block.structure_type == ACCELERATION_STRUCTURE_FEATURES)
        {
            let supported = chain.values(position + 1);
            if self.blocks[position]
                .values
                .get(host_commands)
                .copied()
                .unwrap_or(0)
                != 0
                && supported.get(host_commands).copied().unwrap_or(0) == 0
            {
                self.blocks[position].values[host_commands] = 0;
                let message = "the replay device does not support acceleration structure host commands, so replay cleared that feature".to_owned();
                Self::degrade(
                    warnings,
                    diagnostics,
                    CapabilityDiagnostic::degraded(
                        GraphicsApi::Vulkan,
                        "acceleration-structure-host-commands",
                        "accelerationStructureHostCommands",
                        CapabilityAction::ClearFeature,
                        message,
                    ),
                );
            }
        }
        let mut clear_performance_query = false;
        if let Some(position) = self
            .blocks
            .iter()
            .position(|block| block.structure_type == PERFORMANCE_QUERY_FEATURES)
        {
            let supported = chain.values(position + 1).to_vec();
            for (field, label) in [
                (0, "performanceCounterQueryPools"),
                (1, "performanceCounterMultipleQueryPools"),
            ] {
                if self.blocks[position]
                    .values
                    .get(field)
                    .copied()
                    .unwrap_or(0)
                    != 0
                    && supported.get(field).copied().unwrap_or(0) == 0
                {
                    self.blocks[position].values[field] = 0;
                    if field == 0 {
                        clear_performance_query = true;
                    }
                    let message = format!(
                        "the replay device does not support {label}, so replay cleared that feature and cannot recreate some performance query pools"
                    );
                    Self::degrade(
                        warnings,
                        diagnostics,
                        CapabilityDiagnostic::degraded(
                            GraphicsApi::Vulkan,
                            "performance-query",
                            label,
                            CapabilityAction::SkipQueries,
                            message,
                        ),
                    );
                }
            }
        }
        if clear_performance_query {
            self.enabled_extensions
                .retain(|name| name != PERFORMANCE_QUERY_EXTENSION);
            self.blocks
                .retain(|block| block.structure_type != PERFORMANCE_QUERY_FEATURES);
        }
        self.settle_supported_features(&queried_features, warnings, diagnostics);
        Ok(())
    }
    pub fn performance_query_enabled(&self) -> bool {
        self.enabled_extensions
            .iter()
            .any(|name| name == PERFORMANCE_QUERY_EXTENSION)
            && self.blocks.iter().any(|block| {
                block.structure_type == PERFORMANCE_QUERY_FEATURES
                    && block.values.first().copied().unwrap_or(0) != 0
            })
    }

    pub fn format_capabilities(&self) -> FormatCapabilities {
        let etc2 = std::mem::offset_of!(vk::PhysicalDeviceFeatures, texture_compression_etc2) / 4;
        let astc =
            std::mem::offset_of!(vk::PhysicalDeviceFeatures, texture_compression_astc_ldr) / 4;
        let bc = std::mem::offset_of!(vk::PhysicalDeviceFeatures, texture_compression_bc) / 4;
        let enabled = |field: usize| self.core.get(field).copied().unwrap_or(0) != 0;
        FormatCapabilities {
            bc: enabled(bc),
            etc2: enabled(etc2),
            astc_ldr: enabled(astc),
        }
    }

    fn adopt_buffer_device_address(&mut self) {
        const VULKAN12: u32 =
            vk::StructureType::PHYSICAL_DEVICE_VULKAN_1_2_FEATURES.as_raw() as u32;
        const KHR_BDA: u32 =
            vk::StructureType::PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES_KHR.as_raw() as u32;
        const OFFSET: usize = (std::mem::offset_of!(
            vk::PhysicalDeviceVulkan12Features<'static>,
            buffer_device_address
        ) - HEADER_BYTES)
            / 4;
        if let Some(block) = self
            .blocks
            .iter_mut()
            .find(|block| block.structure_type == VULKAN12)
        {
            block.values.resize(block.values.len().max(OFFSET + 1), 0);
            block.values[OFFSET] = 1;
            return;
        }
        if let Some(block) = self
            .blocks
            .iter_mut()
            .find(|block| block.structure_type == KHR_BDA)
        {
            if block.values.is_empty() {
                block.values.push(1);
            } else {
                block.values[0] = 1;
            }
            return;
        }
        if self.device_api_version >= vk::API_VERSION_1_2 {
            let mut values = vec![0u32; OFFSET + 1];
            values[OFFSET] = 1;
            self.blocks.push(FeatureBlock::of(
                VULKAN12,
                "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES",
                values,
            ));
            return;
        }
        self.blocks.push(FeatureBlock::of(
            KHR_BDA,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES",
            vec![1],
        ));
        if !self
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_KHR_buffer_device_address")
        {
            self.enabled_extensions
                .push("VK_KHR_buffer_device_address".to_owned());
        }
    }

    pub fn require_timeline_semaphore(&mut self) {
        self.adopt_timeline_semaphore();
        self.normalize();
    }

    fn adopt_timeline_semaphore(&mut self) {
        const VULKAN12: u32 =
            vk::StructureType::PHYSICAL_DEVICE_VULKAN_1_2_FEATURES.as_raw() as u32;
        const KHR_TIMELINE: u32 =
            vk::StructureType::PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES.as_raw() as u32;
        let offset = (std::mem::offset_of!(vk::PhysicalDeviceVulkan12Features, timeline_semaphore)
            - HEADER_BYTES)
            / 4;
        if let Some(block) = self
            .blocks
            .iter_mut()
            .find(|block| block.structure_type == VULKAN12)
        {
            block.values.resize(block.values.len().max(offset + 1), 0);
            block.values[offset] = 1;
            return;
        }
        if let Some(block) = self
            .blocks
            .iter_mut()
            .find(|block| block.structure_type == KHR_TIMELINE)
        {
            if block.values.is_empty() {
                block.values.push(1);
            } else {
                block.values[0] = 1;
            }
            return;
        }
        if self.device_api_version >= vk::API_VERSION_1_2 {
            let mut values = vec![0u32; offset + 1];
            values[offset] = 1;
            self.blocks.push(FeatureBlock::of(
                VULKAN12,
                "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES",
                values,
            ));
            return;
        }
        self.blocks.push(FeatureBlock::of(
            KHR_TIMELINE,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES",
            vec![1],
        ));
        if !self
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_KHR_timeline_semaphore")
        {
            self.enabled_extensions
                .push("VK_KHR_timeline_semaphore".to_owned());
        }
    }

    pub fn enabled_extensions(&self) -> &[String] {
        &self.enabled_extensions
    }

    pub fn feature_blocks(&self) -> &[FeatureBlock] {
        &self.blocks
    }

    pub fn instance_api_version(&self) -> u32 {
        self.instance_api_version
    }

    pub fn device_api_version(&self) -> u32 {
        self.device_api_version
    }

    pub fn device_flags(&self) -> u32 {
        self.device_flags
    }

    pub fn reserved_external_compute_queues(&self) -> Option<u32> {
        self.reserved_external_compute_queues
    }

    pub fn device_create_options(&self) -> &godray_model::vulkan::DeviceCreateOptions {
        &self.device_create
    }

    pub fn queues(&self) -> &[DeviceQueue] {
        &self.queues
    }

    pub fn queue_priorities(&self, queue: &DeviceQueue) -> Vec<f32> {
        if queue.priorities.is_empty()
            && !self
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_KHR_maintenance12")
        {
            vec![1.0; queue.queue_count() as usize]
        } else {
            queue.priorities.clone()
        }
    }

    fn clear_internally_synchronized_queues(&mut self) {
        const INTERNALLY_SYNCHRONIZED_BIT_KHR: u32 = 4;
        for queue in &mut self.queues {
            queue.flags &= !INTERNALLY_SYNCHRONIZED_BIT_KHR;
        }
    }

    pub fn extensions(&self, available: &[String]) -> Result<Vec<String>, Error> {
        require_extensions(&self.enabled_extensions, available)
            .map_err(Error::MissingDeviceExtension)
    }

    pub fn instance_extensions(&self, available: &[String]) -> Result<Vec<String>, Error> {
        require_extensions(&self.instance_extensions, available)
            .map_err(Error::MissingInstanceExtension)
    }

    pub fn missing_features(
        &self,
        entry: &ash::Entry,
        instance: &ash::Instance,
        physical: vk::PhysicalDevice,
    ) -> Result<Vec<String>, Error> {
        let query = self.feature_query();
        if let FeatureQuery::Core = query {
            let supported = unsafe { instance.get_physical_device_features(physical) };
            return Ok(compare_core(&self.core, &supported));
        }
        let mut blocks = Vec::with_capacity(self.blocks.len() + 1);
        blocks.push(FeatureBlock::of(
            CORE_TYPE,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2",
            self.core.clone(),
        ));
        blocks.extend(self.blocks.iter().cloned());
        let mut chain = FeatureChain::build(&blocks);
        let head = chain.features2_head();
        if let FeatureQuery::Extension = query {
            let loader = ash::khr::get_physical_device_properties2::Instance::new(entry, instance);
            unsafe { loader.get_physical_device_features2(physical, &mut *head) };
        } else {
            unsafe { instance.get_physical_device_features2(physical, &mut *head) };
        }
        Ok(chain.unsupported(&blocks))
    }

    pub fn chain(&self) -> FeatureChain {
        let mut blocks = Vec::with_capacity(self.blocks.len() + 1);
        blocks.push(FeatureBlock::of(
            CORE_TYPE,
            "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2",
            self.core.clone(),
        ));
        blocks.extend(self.blocks.iter().cloned());
        FeatureChain::build(&blocks)
    }

    pub fn memory_requirements2(&self) -> bool {
        self.device_api_version >= vk::API_VERSION_1_1
            || self
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_KHR_get_memory_requirements2")
    }

    pub fn render_pass2(&self) -> bool {
        self.device_api_version >= vk::API_VERSION_1_2
            || self
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_KHR_create_renderpass2")
    }

    pub fn separate_depth_stencil_layouts(&self) -> bool {
        let field = |type_mask: u32| {
            self.blocks
                .iter()
                .find(|block| block.structure_type == type_mask)
        };
        let split = vk::StructureType::PHYSICAL_DEVICE_SEPARATE_DEPTH_STENCIL_LAYOUTS_FEATURES
            .as_raw() as u32;
        let vulkan_1_2 = vk::StructureType::PHYSICAL_DEVICE_VULKAN_1_2_FEATURES.as_raw() as u32;
        let offset = (std::mem::offset_of!(
            vk::PhysicalDeviceVulkan12Features,
            separate_depth_stencil_layouts
        ) - HEADER_BYTES)
            / 4;
        if let Some(block) = field(split) {
            return block.values.first().copied().unwrap_or(0) != 0;
        }
        field(vulkan_1_2)
            .and_then(|block| block.values.get(offset).copied())
            .unwrap_or(0)
            != 0
    }

    fn feature_query(&self) -> FeatureQuery {
        if self.instance_api_version >= vk::API_VERSION_1_1 {
            return FeatureQuery::Core11;
        }
        if self
            .instance_extensions
            .iter()
            .any(|name| name == PROPERTIES_2_EXTENSION)
        {
            return FeatureQuery::Extension;
        }
        FeatureQuery::Core
    }
}

enum FeatureQuery {
    Core,
    Extension,
    Core11,
}

fn require_extensions(captured: &[String], available: &[String]) -> Result<Vec<String>, String> {
    let mut enabled = Vec::with_capacity(captured.len());
    for extension in captured {
        if !available.iter().any(|candidate| candidate == extension) {
            return Err(extension.clone());
        }
        enabled.push(extension.clone());
    }
    Ok(enabled)
}

fn split_core(blocks: &[FeatureBlock]) -> (Vec<u32>, Vec<FeatureBlock>) {
    let mut core = Vec::new();
    let mut rest = Vec::with_capacity(blocks.len());
    for block in blocks {
        if block.structure_type == CORE_TYPE && core.is_empty() {
            core = block.values.clone();
        } else {
            rest.push(block.clone());
        }
    }
    core.resize(CORE_WORDS, 0);
    (core, rest)
}

fn compare_core(captured: &[u32], supported: &vk::PhysicalDeviceFeatures) -> Vec<String> {
    let base = std::ptr::from_ref(supported).cast::<u32>();
    let count = size_of::<vk::PhysicalDeviceFeatures>() / 4;
    let words = unsafe { std::slice::from_raw_parts(base, count) };
    let mut missing = Vec::new();
    for (index, value) in captured.iter().enumerate().take(count) {
        if *value != 0 && words.get(index).copied().unwrap_or(0) == 0 {
            missing.push(format!("PHYSICAL_DEVICE_FEATURES_2[{index}]"));
        }
    }
    missing
}

pub struct FeatureChain {
    storage: Vec<u64>,
    offsets: Vec<usize>,
    counts: Vec<usize>,
}

impl FeatureChain {
    pub fn build(blocks: &[FeatureBlock]) -> Self {
        let mut total = 0usize;
        let mut offsets = Vec::with_capacity(blocks.len());
        let mut counts = Vec::with_capacity(blocks.len());
        for block in blocks {
            offsets.push(total * 8);
            counts.push(block.values.len());
            total += HEADER_WORDS + block.values.len().div_ceil(2) + GUARD_WORDS;
        }
        let mut storage = vec![0u64; total.max(1)];
        for (index, block) in blocks.iter().enumerate() {
            let base = offsets[index];
            let next = match offsets.get(index + 1) {
                Some(offset) => unsafe { storage.as_ptr().cast::<u8>().add(*offset).cast() },
                None => std::ptr::null(),
            };
            let node = unsafe { storage.as_mut_ptr().cast::<u8>().add(base) };
            unsafe {
                node.cast::<u32>().write(block.structure_type);
                node.add(8).cast::<*const c_void>().write(next);
                std::ptr::copy_nonoverlapping(
                    block.values.as_ptr().cast::<u8>(),
                    node.add(HEADER_BYTES),
                    block.values.len() * 4,
                );
            }
        }
        Self {
            storage,
            offsets,
            counts,
        }
    }

    pub fn head(&mut self) -> *const c_void {
        if self.offsets.is_empty() {
            return std::ptr::null();
        }
        self.storage.as_mut_ptr().cast()
    }

    pub fn features2_head(&mut self) -> *mut vk::PhysicalDeviceFeatures2<'_> {
        self.storage.as_mut_ptr().cast()
    }

    pub fn unsupported(&self, blocks: &[FeatureBlock]) -> Vec<String> {
        let mut missing = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            let supported = self.values(index);
            for field in block.enabled() {
                if supported.get(field).copied().unwrap_or(0) == 0 {
                    missing.push(format!("{}[{field}]", block.name));
                }
            }
        }
        missing
    }

    pub(crate) fn values(&self, index: usize) -> &[u32] {
        let base = unsafe {
            self.storage
                .as_ptr()
                .cast::<u8>()
                .add(self.offsets[index] + HEADER_BYTES)
                .cast::<u32>()
        };
        unsafe { std::slice::from_raw_parts(base, self.counts[index]) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(
        device_api_version: u32,
        enabled_extensions: &[&str],
        blocks: Vec<FeatureBlock>,
    ) -> Profile {
        Profile {
            instance_api_version: device_api_version,
            device_api_version,
            device_flags: 0,
            enabled_extensions: enabled_extensions
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            instance_extensions: Vec::new(),
            core: Vec::new(),
            blocks,
            queues: Vec::new(),
            reserved_external_compute_queues: None,
            used_features: Vec::new(),
            device_create: godray_model::vulkan::DeviceCreateOptions::default(),
        }
    }

    fn values(profile: &Profile, structure_type: u32) -> &[u32] {
        &profile
            .blocks
            .iter()
            .find(|block| block.structure_type == structure_type)
            .expect("promoted feature block exists")
            .values
    }

    #[test]
    fn normalizes_promoted_vulkan_extensions_into_core_feature_blocks() {
        let mut profile = profile(
            API_VERSION_1_4,
            &[
                "VK_KHR_push_descriptor",
                "VK_KHR_dynamic_rendering",
                "VK_KHR_maintenance5",
                "VK_KHR_swapchain",
                "VK_EXT_sampler_filter_minmax",
                "VK_EXT_descriptor_indexing",
            ],
            vec![
                FeatureBlock::of(1_000_044_003, "dynamic rendering", vec![1]),
                FeatureBlock::of(1_000_470_000, "maintenance5", vec![1]),
                FeatureBlock::of(1_000_161_001, "descriptor indexing", vec![0; 20]),
            ],
        );
        profile.blocks[2].values[0] = 1;
        profile.blocks[2].values[19] = 1;
        profile.normalize();

        assert_eq!(values(&profile, VULKAN13_FEATURES)[12], 1);
        let vulkan14 = values(&profile, VULKAN14_FEATURES);
        assert_eq!(vulkan14[15], 1);
        assert_eq!(vulkan14[20], 1);
        let vulkan12 = values(&profile, VULKAN12_FEATURES);
        assert_eq!(vulkan12[9], 1);
        assert_eq!(vulkan12[10], 1);
        assert_eq!(vulkan12[29], 1);
        assert_eq!(vulkan12[30], 1);
        assert!(
            !profile
                .blocks
                .iter()
                .any(|block| block.structure_type == 1_000_044_003
                    || block.structure_type == 1_000_470_000
                    || block.structure_type == 1_000_161_001)
        );
        assert!(
            profile
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_KHR_swapchain")
        );
        for extension in [
            "VK_KHR_push_descriptor",
            "VK_KHR_dynamic_rendering",
            "VK_KHR_maintenance5",
            "VK_EXT_sampler_filter_minmax",
            "VK_EXT_descriptor_indexing",
        ] {
            assert!(
                !profile
                    .enabled_extensions
                    .iter()
                    .any(|name| name == extension)
            );
        }
    }

    #[test]
    fn capability_rules_require_used_new_features_and_degrade_unused_ones() {
        let mut required = profile(
            API_VERSION_1_4,
            &["VK_KHR_device_address_commands"],
            vec![FeatureBlock::of(
                1_000_318_006,
                "device address commands",
                vec![1],
            )],
        );
        required
            .used_features
            .push("DeviceAddressCommandsKHR".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        required.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.capability == "device-address-commands"
                    && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
            }),
            "missing device address commands must be required: {diagnostics:?}"
        );
        assert!(
            !required
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_KHR_device_address_commands")
        );

        let mut unused = profile(
            API_VERSION_1_4,
            &["VK_EXT_shader_uniform_buffer_unsized_array"],
            vec![FeatureBlock::of(
                1_000_642_000,
                "unsized uniform buffer array",
                vec![1],
            )],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        unused.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "shader-uniform-buffer-unsized-array"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(
            !unused
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_EXT_shader_uniform_buffer_unsized_array")
        );

        let mut partitioned = profile(
            API_VERSION_1_4,
            &["VK_EXT_shader_subgroup_partitioned"],
            vec![FeatureBlock::of(
                1_000_662_000,
                "shader subgroup partitioned",
                vec![1],
            )],
        );
        partitioned
            .used_features
            .push("GroupNonUniformPartitionedEXT".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        partitioned.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "shader-subgroup-partitioned"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(
            !partitioned
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_EXT_shader_subgroup_partitioned")
        );

        let mut multi_level = profile(
            API_VERSION_1_4,
            &["VK_AMDX_multi_level_acceleration_structure"],
            vec![FeatureBlock::of(
                1_000_648_000,
                "multi-level acceleration structure",
                vec![1],
            )],
        );
        multi_level
            .used_features
            .push("RayTracingMultiLevelAccelerationStructureAMDX".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        multi_level.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "multi-level-acceleration-structure"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(
            !multi_level
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_AMDX_multi_level_acceleration_structure")
        );

        let mut group_handles = profile(
            API_VERSION_1_4,
            &["VK_KHR_pipeline_library_group_handles"],
            vec![FeatureBlock::of(
                1_000_498_000,
                "pipeline library group handles",
                vec![1],
            )],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        group_handles.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "pipeline-library-group-handles"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(
            !group_handles
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_KHR_pipeline_library_group_handles")
        );

        let mut tiling = profile(
            API_VERSION_1_4,
            &["VK_EXT_image_tiling_control"],
            vec![FeatureBlock::of(
                1_000_687_000,
                "image tiling control",
                vec![1],
            )],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        tiling.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "image-tiling-control"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(
            !tiling
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_EXT_image_tiling_control")
        );

        let mut conversion_zero = profile(
            API_VERSION_1_4,
            &[
                "VK_EXT_zero_initialize_device_memory",
                "VK_KHR_extended_flags",
                "VK_KHR_maintenance12",
            ],
            vec![
                FeatureBlock::of(1_000_620_000, "zero initialize device memory", vec![1]),
                FeatureBlock::of(1_000_668_004, "extended flags", vec![1]),
                FeatureBlock::of(1_000_680_000, "maintenance12", vec![1]),
            ],
        );
        conversion_zero.queues = vec![DeviceQueue {
            index: 0,
            flags: 0,
            count: 1,
            priorities: Vec::new(),
        }];
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        conversion_zero.relax_extensions(&[], &mut warnings, &mut diagnostics);
        for capability in [
            "zero-initialize-device-memory",
            "extended-flags",
            "maintenance12",
        ] {
            assert!(
                diagnostics.iter().any(|diagnostic| {
                    diagnostic.capability == capability
                        && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
                }),
                "missing degraded diagnostic for {capability}: {diagnostics:?}"
            );
        }
        assert!(conversion_zero.enabled_extensions.is_empty());
        assert_eq!(
            conversion_zero.queue_priorities(&conversion_zero.queues[0]),
            vec![1.0]
        );

        let mut primitive = profile(
            API_VERSION_1_4,
            &["VK_EXT_primitive_restart_index"],
            vec![FeatureBlock::of(
                1_000_678_000,
                "primitive restart index",
                vec![1],
            )],
        );
        primitive
            .used_features
            .push("PrimitiveRestartIndex".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        primitive.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "primitive-restart-index"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));

        let mut alignment = profile(
            API_VERSION_1_4,
            &["VK_VALVE_buffer_device_address_allocation_alignment"],
            vec![FeatureBlock::of(
                1_000_709_000,
                "buffer device address allocation alignment",
                vec![1],
            )],
        );
        alignment
            .used_features
            .push("BufferDeviceAddressAllocationAlignmentVALVE".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        alignment.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "buffer-device-address-allocation-alignment"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));

        let mut image_processing = profile(
            API_VERSION_1_4,
            &[
                "VK_QCOM_image_processing3",
                "VK_QCOM_shader_multiple_wait_queues",
            ],
            vec![
                FeatureBlock::of(1_000_303_000, "image processing3", vec![1, 0, 0]),
                FeatureBlock::of(1_000_304_000, "multiple wait queues", vec![1]),
            ],
        );
        image_processing
            .used_features
            .push("ImageGatherLinearQCOM".to_owned());
        image_processing
            .used_features
            .push("MultipleWaitQueuesQCOM".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        image_processing.relax_extensions(&[], &mut warnings, &mut diagnostics);
        for capability in ["image-processing3", "shader-multiple-wait-queues"] {
            assert!(diagnostics.iter().any(|diagnostic| {
                diagnostic.capability == capability
                    && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
            }));
        }
    }

    #[test]
    fn shader_and_presentation_capability_rules_negotiate_support() {
        let mut tile = profile(
            API_VERSION_1_4,
            &["VK_EXT_shader_tile_image"],
            vec![FeatureBlock::of(
                1_000_395_000,
                "shader tile image",
                vec![1, 0, 0],
            )],
        );
        tile.used_features
            .push("TileImageColorReadAccessEXT".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        tile.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "shader-tile-image"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(
            !tile
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_EXT_shader_tile_image")
        );
        assert!(
            !tile
                .blocks
                .iter()
                .any(|block| block.structure_type == 1_000_395_000)
        );

        let mut unused_tile = profile(
            API_VERSION_1_4,
            &["VK_EXT_shader_tile_image"],
            vec![FeatureBlock::of(
                1_000_395_000,
                "shader tile image",
                vec![1, 0, 0],
            )],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        unused_tile.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "shader-tile-image"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));

        let mut reorder = profile(
            API_VERSION_1_4,
            &[
                "VK_KHR_ray_tracing_pipeline",
                "VK_EXT_ray_tracing_invocation_reorder",
            ],
            vec![FeatureBlock::of(
                1_000_581_000,
                "invocation reorder",
                vec![1],
            )],
        );
        reorder
            .used_features
            .push("ShaderInvocationReorderEXT".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        reorder.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "ray-tracing-invocation-reorder-ext"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(
            !reorder
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_EXT_ray_tracing_invocation_reorder")
        );
        assert!(
            !reorder
                .blocks
                .iter()
                .any(|block| block.structure_type == 1_000_581_000)
        );

        let mut vertex = profile(
            API_VERSION_1_4,
            &[
                "VK_KHR_device_address_commands",
                "VK_EXT_vertex_address_binding_unrestricted",
            ],
            vec![FeatureBlock::of(
                1_000_679_000,
                "vertex address binding unrestricted",
                vec![1],
            )],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        vertex.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "vertex-address-binding-unrestricted"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(
            !vertex
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_EXT_vertex_address_binding_unrestricted")
        );
        assert!(
            !vertex
                .blocks
                .iter()
                .any(|block| block.structure_type == 1_000_679_000)
        );

        let mut presentation = profile(
            API_VERSION_1_4,
            &[
                "VK_EXT_present_timing",
                "VK_KHR_present_id",
                "VK_GOOGLE_hdr_SMPTE_ST_2094_50_metadata",
                "VK_HUAWEI_hdr_vivid",
                "VK_NV_private_data_base_handle",
                "VK_EXT_external_semaphore_drm_syncobj",
                "VK_NV_present_barrier",
            ],
            vec![
                FeatureBlock::of(1_000_208_000, "present timing", vec![1, 0, 0]),
                FeatureBlock::of(1_000_294_001, "present id", vec![1]),
                FeatureBlock::of(1_000_718_000, "hdr smpte", vec![1]),
                FeatureBlock::of(1_000_590_000, "hdr vivid", vec![1]),
                FeatureBlock::of(1_000_707_000, "private data base handle", vec![1]),
                FeatureBlock::of(1_000_677_000, "external semaphore syncobj", vec![1]),
                FeatureBlock::of(1_000_292_000, "present barrier", vec![1]),
            ],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        presentation.relax_extensions(&[], &mut warnings, &mut diagnostics);
        for capability in [
            "present-timing",
            "present-id",
            "hdr-smpte-st-209450",
            "hdr-vivid",
            "private-data-base-handle",
            "external-semaphore-drm-syncobj",
            "present-barrier",
        ] {
            assert!(
                diagnostics.iter().any(|diagnostic| {
                    diagnostic.capability == capability
                        && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
                }),
                "missing degraded diagnostic for {capability}: {diagnostics:?}"
            );
        }
        assert!(presentation.enabled_extensions.is_empty());
        assert!(presentation.blocks.is_empty());

        let mut conversion = profile(
            API_VERSION_1_4,
            &[
                "VK_KHR_cooperative_matrix",
                "VK_QCOM_cooperative_matrix_conversion",
            ],
            vec![
                FeatureBlock::of(1_000_506_000, "cooperative matrix", vec![1, 0]),
                FeatureBlock::of(1_000_172_000, "cooperative matrix conversion", vec![1]),
            ],
        );
        conversion
            .used_features
            .push("CooperativeMatrixConversionQCOM".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        conversion.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "cooperative-matrix-conversion"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(
            !conversion
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_QCOM_cooperative_matrix_conversion")
        );
        assert!(
            !conversion
                .blocks
                .iter()
                .any(|block| block.structure_type == 1_000_172_000)
        );

        let mut mixed = profile(
            API_VERSION_1_4,
            &["VK_VALVE_shader_mixed_float_dot_product"],
            vec![FeatureBlock::of(
                1_000_673_000,
                "mixed float dot product",
                vec![0, 0, 0, 1],
            )],
        );
        mixed
            .used_features
            .push("DotProductFloat8AccFloat32VALVE".to_owned());
        mixed.used_features.push("Float8EXT".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        mixed.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "shader-mixed-float-dot-product"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(mixed.enabled_extensions.is_empty());
        assert!(mixed.blocks.is_empty());

        let mut queues = profile(
            API_VERSION_1_4,
            &["VK_KHR_internally_synchronized_queues"],
            vec![FeatureBlock::of(
                1_000_504_000,
                "internally synchronized queues",
                vec![1],
            )],
        );
        queues.queues = vec![DeviceQueue {
            index: 0,
            flags: 4,
            count: 1,
            priorities: vec![1.0],
        }];
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        queues.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "internally-synchronized-queues"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(queues.enabled_extensions.is_empty());
        assert!(queues.blocks.is_empty());
        assert_eq!(queues.queues[0].flags, 0);
    }

    #[test]
    fn remaining_extension_capability_rules_negotiate_support() {
        let mut tensor_required = profile(
            API_VERSION_1_4,
            &["VK_ARM_tensors", "VK_ARM_tensor_controls"],
            Vec::new(),
        );
        tensor_required
            .used_features
            .push("TensorControlsARM".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        tensor_required.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "tensor-controls"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(
            !tensor_required
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_ARM_tensor_controls")
        );

        let mut tensor_unused = profile(
            API_VERSION_1_4,
            &["VK_ARM_tensors", "VK_ARM_tensor_controls"],
            Vec::new(),
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        tensor_unused.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "tensor-controls"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));

        let mut feedback = profile(
            API_VERSION_1_4,
            &["VK_KHR_video_encode_queue", "VK_KHR_video_encode_feedback2"],
            vec![FeatureBlock::of(
                1_000_598_000,
                "video encode feedback2",
                vec![1],
            )],
        );
        feedback
            .used_features
            .push("VideoEncodeFeedback2KHR".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        feedback.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "video-encode-feedback2"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(
            !feedback
                .enabled_extensions
                .iter()
                .any(|name| name == "VK_KHR_video_encode_feedback2")
        );
        assert!(feedback.blocks.is_empty());

        let mut unused_feedback = profile(
            API_VERSION_1_4,
            &["VK_KHR_video_encode_queue", "VK_KHR_video_encode_feedback2"],
            vec![FeatureBlock::of(
                1_000_598_000,
                "video encode feedback2",
                vec![1],
            )],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        unused_feedback.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "video-encode-feedback2"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));

        let mut rate_limited = profile(
            API_VERSION_1_4,
            &[
                "VK_KHR_video_encode_quantization_map",
                "VK_NV_video_encode_rate_limited_quantization_map",
            ],
            vec![FeatureBlock::of(
                1_000_717_000,
                "video encode rate limited quantization map",
                vec![1],
            )],
        );
        rate_limited
            .used_features
            .push("VideoEncodeRateLimitedQuantizationMapNV".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        rate_limited.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "video-encode-rate-limited-quantization-map"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(rate_limited.blocks.is_empty());

        let mut filter = profile(API_VERSION_1_4, &["VK_IMG_filter_linear_2d"], Vec::new());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        filter.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "img-filter-linear-2d"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(filter.enabled_extensions.is_empty());

        let mut counters = profile(
            API_VERSION_1_4,
            &["VK_ARM_performance_counters_by_region"],
            vec![FeatureBlock::of(
                1_000_605_000,
                "performance counters by region",
                vec![1],
            )],
        );
        counters
            .used_features
            .push("PerformanceCountersByRegionARM".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        counters.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "performance-counters-by-region"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(counters.blocks.is_empty());
    }

    #[test]
    fn object_creation_pnext_capability_rules_negotiate_support() {
        let mut unsupported = profile(
            API_VERSION_1_4,
            &[
                "VK_EXT_image_drm_format_modifier",
                "VK_EXT_pipeline_robustness",
                "VK_EXT_depth_bias_control",
                "VK_EXT_color_write_enable",
                "VK_EXT_blend_operation_advanced",
                "VK_EXT_border_color_swizzle",
                "VK_EXT_attachment_feedback_loop_layout",
                "VK_KHR_unified_image_layouts",
                "VK_EXT_application_parameters",
                "VK_AMD_memory_overallocation_behavior",
                "VK_ARM_scheduling_controls",
            ],
            vec![
                FeatureBlock::of(1_000_068_001, "pipeline robustness", vec![1]),
                FeatureBlock::of(1_000_283_000, "depth bias control", vec![1, 0, 0, 0]),
                FeatureBlock::of(1_000_381_000, "color write enable", vec![1]),
                FeatureBlock::of(1_000_148_000, "blend advanced", vec![1]),
                FeatureBlock::of(1_000_411_000, "border swizzle", vec![1, 0]),
                FeatureBlock::of(1_000_339_000, "feedback loop layout", vec![1]),
                FeatureBlock::of(1_000_527_000, "unified layouts", vec![1, 0]),
                FeatureBlock::of(1_000_417_001, "scheduling controls", vec![1]),
            ],
        );
        unsupported.device_create.shader_core_count = Some(8);
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        unsupported.relax_extensions(&[], &mut warnings, &mut diagnostics);
        for capability in [
            "image-drm-format-modifier",
            "pipeline-robustness",
            "depth-bias-control",
            "color-write-enable",
            "blend-operation-advanced",
            "border-color-swizzle",
            "attachment-feedback-loop-layout",
            "unified-image-layouts",
            "application-parameters",
            "memory-overallocation-behavior",
            "scheduling-controls",
        ] {
            assert!(
                diagnostics.iter().any(|diagnostic| {
                    diagnostic.capability == capability
                        && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
                }),
                "missing degraded diagnostic for {capability}: {diagnostics:?}"
            );
        }
        assert!(unsupported.enabled_extensions.is_empty());
        assert!(unsupported.blocks.is_empty());
        assert_eq!(unsupported.device_create.shader_core_count, Some(8));

        let available: Vec<String> = [
            "VK_EXT_image_drm_format_modifier",
            "VK_EXT_depth_bias_control",
            "VK_EXT_color_write_enable",
            "VK_EXT_blend_operation_advanced",
            "VK_EXT_custom_border_color",
            "VK_EXT_border_color_swizzle",
            "VK_EXT_attachment_feedback_loop_layout",
            "VK_KHR_unified_image_layouts",
            "VK_EXT_application_parameters",
            "VK_AMD_memory_overallocation_behavior",
            "VK_ARM_shader_core_builtins",
            "VK_ARM_scheduling_controls",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let mut supported = profile(
            API_VERSION_1_4,
            &[
                "VK_EXT_image_drm_format_modifier",
                "VK_EXT_depth_bias_control",
                "VK_EXT_color_write_enable",
                "VK_EXT_blend_operation_advanced",
                "VK_EXT_custom_border_color",
                "VK_EXT_border_color_swizzle",
                "VK_EXT_attachment_feedback_loop_layout",
                "VK_KHR_unified_image_layouts",
                "VK_EXT_application_parameters",
                "VK_AMD_memory_overallocation_behavior",
                "VK_ARM_shader_core_builtins",
                "VK_ARM_scheduling_controls",
            ],
            vec![
                FeatureBlock::of(1_000_283_000, "depth bias control", vec![1, 0, 0, 0]),
                FeatureBlock::of(1_000_381_000, "color write enable", vec![1]),
                FeatureBlock::of(1_000_148_000, "blend advanced", vec![1]),
                FeatureBlock::of(1_000_411_000, "border swizzle", vec![1, 0]),
                FeatureBlock::of(1_000_339_000, "feedback loop layout", vec![1]),
                FeatureBlock::of(1_000_527_000, "unified layouts", vec![1, 0]),
                FeatureBlock::of(1_000_417_001, "scheduling controls", vec![1]),
            ],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        supported.relax_extensions(&available, &mut warnings, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(supported.enabled_extensions.len(), 12);
        assert_eq!(supported.blocks.len(), 7);
    }

    #[test]
    fn promoted_vulkan14_shader_rules_survive_and_settle_feature_slices() {
        let mut core14 = vec![0u32; 21];
        core14[20] = 1;
        let mut promoted = profile(
            API_VERSION_1_4,
            &[
                "VK_KHR_shader_subgroup_rotate",
                "VK_KHR_shader_expect_assume",
            ],
            vec![
                FeatureBlock::of(1_000_416_000, "subgroup rotate", vec![1, 1]),
                FeatureBlock::of(1_000_544_000, "expect assume", vec![1]),
                FeatureBlock::of(VULKAN14_FEATURES, "vulkan 1.4", core14),
            ],
        );
        promoted.normalize();
        let vulkan14 = values(&promoted, VULKAN14_FEATURES);
        assert_eq!(
            (vulkan14[1], vulkan14[2], vulkan14[4], vulkan14[20]),
            (1, 1, 1, 1)
        );
        assert!(!promoted.enabled_extensions.iter().any(|name| {
            name == "VK_KHR_shader_subgroup_rotate" || name == "VK_KHR_shader_expect_assume"
        }));

        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        promoted.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(
            promoted
                .blocks
                .iter()
                .any(|block| block.structure_type == VULKAN14_FEATURES)
        );

        let mut supported14 = vec![0u32; 21];
        supported14[1] = 1;
        supported14[20] = 1;
        promoted.settle_supported_features(
            &[(VULKAN14_FEATURES, supported14)],
            &mut warnings,
            &mut diagnostics,
        );
        let vulkan14 = values(&promoted, VULKAN14_FEATURES);
        assert_eq!(
            (vulkan14[1], vulkan14[2], vulkan14[4], vulkan14[20]),
            (1, 0, 0, 1)
        );
        for capability in ["shader-subgroup-rotate", "shader-expect-assume"] {
            assert!(diagnostics.iter().any(|diagnostic| {
                diagnostic.capability == capability
                    && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
            }));
        }
    }

    #[test]
    fn modern_extension_rules_use_capture_feature_requirements() {
        let mut restart_used = profile(
            API_VERSION_1_4,
            &["VK_EXT_primitive_topology_list_restart"],
            vec![FeatureBlock::of(1_000_356_000, "list restart", vec![1, 0])],
        );
        restart_used
            .used_features
            .push("PrimitiveTopologyListRestart".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        restart_used.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "primitive-topology-list-restart"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));
        assert!(restart_used.blocks.is_empty());

        let mut restart_unused = profile(
            API_VERSION_1_4,
            &["VK_EXT_primitive_topology_list_restart"],
            vec![FeatureBlock::of(1_000_356_000, "list restart", vec![0, 1])],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        restart_unused.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "primitive-topology-list-restart"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));

        let mut clamp = profile(
            API_VERSION_1_4,
            &["VK_EXT_depth_clamp_zero_one"],
            vec![FeatureBlock::of(
                1_000_421_000,
                "depth clamp zero one",
                vec![1],
            )],
        );
        clamp.used_features.push("DepthClampZeroOne".to_owned());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        clamp.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "depth-clamp-zero-one"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_REQUIRED
        }));

        let mut boundary = profile(
            API_VERSION_1_4,
            &["VK_EXT_frame_boundary"],
            vec![FeatureBlock::of(1_000_375_000, "frame boundary", vec![1])],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        boundary.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "frame-boundary"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(boundary.enabled_extensions.is_empty());
        assert!(boundary.blocks.is_empty());

        let mut refresh = profile(API_VERSION_1_4, &["VK_KHR_object_refresh"], Vec::new());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        refresh.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "object-refresh"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(refresh.enabled_extensions.is_empty());

        let mut pipeline_opacity = profile(
            API_VERSION_1_4,
            &[
                "VK_ARM_pipeline_opacity_micromap",
                "VK_EXT_opacity_micromap",
                "VK_KHR_acceleration_structure",
                "VK_KHR_device_address_commands",
            ],
            vec![FeatureBlock::of(
                1_000_596_000,
                "pipeline opacity micromap",
                vec![1],
            )],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        pipeline_opacity.relax_extensions(&[], &mut warnings, &mut diagnostics);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.capability == "pipeline-opacity-micromap"
                && diagnostic.code == godray_model::capability::CODE_REPLAY_DEGRADED
        }));
        assert!(pipeline_opacity.blocks.is_empty());
    }
}
