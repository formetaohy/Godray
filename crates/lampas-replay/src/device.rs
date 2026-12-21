use std::ffi::{CStr, c_void};

use ash::vk::{self, Handle};
use lampas_core::GraphicsApi;
use lampas_frame::Capture;
use lampas_model::capability::{
    CapabilityAction, CapabilityDiagnostic, VULKAN_CAPABILITY_RULES, vulkan_capability_degraded,
    vulkan_capability_required, vulkan_rule_by_extension,
};
use lampas_model::vulkan::{DeviceQueue, FeatureBlock, Object, SHADER_CODE_TYPE_SPIRV};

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
                    .expect("lampas physical device choices are not empty"),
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
                .expect("lampas device group has an unused member");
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
                    .expect("lampas physical device choices are not empty")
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
    pub queues: Vec<lampas_model::vulkan::QueueInfo>,
    pub target_physical_name: Option<String>,
    pub group_target_names: Vec<Option<String>>,
    pub driver_states: Vec<lampas_model::vulkan::DriverState>,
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
    shader_features: Vec<String>,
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
        let driver_states: Vec<lampas_model::vulkan::DriverState> = capture_physicals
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
            | "VK_EXT_surface_maintenance1"
            | "VK_EXT_swapchain_colorspace"
            | "VK_KHR_display"
            | "VK_KHR_get_display_properties2"
            | "VK_KHR_display_swapchain"
            | "VK_EXT_direct_mode_display"
            | "VK_EXT_display_surface_counter"
            | "VK_EXT_acquire_xlib_display"
            | "VK_EXT_acquire_drm_display"
            | "VK_NV_acquire_winrt_display"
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
    )
}

const ASTC_HDR_FEATURES: u32 = 1_000_066_000;
const ASTC_DECODE_FEATURES: u32 = 1_000_067_001;
const ACCELERATION_STRUCTURE_FEATURES: u32 = 1_000_150_013;
const PERFORMANCE_QUERY_FEATURES: u32 = 1_000_116_000;
const PERFORMANCE_QUERY_EXTENSION: &str = "VK_KHR_performance_query";
const VULKAN13_FEATURES: u32 = 53;
const VULKAN14_FEATURES: u32 = 55;
const API_VERSION_1_4: u32 = (1 << 22) | (4 << 12);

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

#[derive(Clone, Copy, Debug, Default)]
pub struct Requirements {
    pub probe_features: bool,
    pub profile_counters: bool,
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
        let mut shader_features = Vec::new();
        for entry in capture.objects.iter() {
            match &entry.object {
                Object::Shader(shader) => {
                    if let Ok(features) = lampas_shader::scan_features(&shader.code) {
                        shader_features.extend(features);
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
                    if let Ok(features) = lampas_shader::scan_features(&words) {
                        shader_features.extend(features);
                    }
                }
                _ => {}
            }
        }
        shader_features.sort();
        shader_features.dedup();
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
            shader_features,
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
        self.promote_vulkan12();
        self.promote_vulkan13();
        self.promote_vulkan14();
        self.promote_extensions();
    }

    fn promote_vulkan12(&mut self) {
        const VULKAN12: u32 =
            vk::StructureType::PHYSICAL_DEVICE_VULKAN_1_2_FEATURES.as_raw() as u32;
        macro_rules! word {
            ($member:ident) => {
                (std::mem::offset_of!(vk::PhysicalDeviceVulkan12Features<'static>, $member)
                    - HEADER_BYTES)
                    / 4
            };
        }
        let spans: [(u32, usize, usize); 13] = [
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
                word!(shader_input_attachment_array_dynamic_indexing),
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
            (1_000_004_003, 12, 1),
            (1_000_006_600, 10, 1),
            (1_000_013_800, 1, 2),
            (1_000_021_500, 6, 1),
            (1_000_022_502, 7, 2),
            (1_000_027_600, 5, 1),
            (1_000_028_000, 13, 1),
            (1_000_029_500, 4, 1),
            (1_000_029_700, 3, 1),
            (1_000_031_407, 9, 1),
            (1_000_032_500, 11, 1),
            (1_000_033_500, 0, 1),
            (1_000_041_300, 14, 1),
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
            (1_000_006_801, 18, 1),
            (1_000_038_800, 0, 1),
            (1_000_023_200, 14, 1),
            (1_000_027_000, 19, 1),
            (1_000_041_600, 1, 2),
            (1_000_046_600, 17, 1),
            (1_000_047_000, 15, 1),
            (1_000_019_002, 11, 2),
            (1_000_052_800, 3, 1),
            (1_000_026_500, 13, 1),
            (1_000_025_900, 5, 6),
            (1_000_054_400, 4, 1),
            (1_000_054_500, 16, 1),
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

    fn degrade(
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
        diagnostic: CapabilityDiagnostic,
    ) {
        warnings.push(diagnostic.message.clone());
        diagnostics.push(diagnostic);
    }

    fn rule_used_by_shader(&self, rule: &lampas_model::capability::VulkanCapabilityRule) -> bool {
        rule.uses_any(&self.shader_features)
    }

    fn capability_unavailable(
        &self,
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
        rule: &lampas_model::capability::VulkanCapabilityRule,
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

    fn settle_supported_features(
        &mut self,
        supported: &[(u32, Vec<u32>)],
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
    ) {
        struct RuleState {
            rule: &'static lampas_model::capability::VulkanCapabilityRule,
            structure: u32,
            captured: Vec<u32>,
            device: Vec<u32>,
        }
        let mut states: Vec<RuleState> = Vec::new();
        for rule in VULKAN_CAPABILITY_RULES {
            let structure = u32::try_from(rule.feature_structure).unwrap_or(u32::MAX);
            let Some(block) = self
                .blocks
                .iter()
                .find(|block| block.structure_type == structure)
            else {
                continue;
            };
            let captured = block.values.clone();
            if !captured.iter().any(|value| *value != 0) {
                continue;
            }
            let device = supported
                .iter()
                .find(|(queried, _)| *queried == structure)
                .map(|(_, values)| values.clone())
                .unwrap_or_default();
            states.push(RuleState {
                rule,
                structure,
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
                    self.shader_features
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
            if state.is_none() && !enabled.iter().any(|name| name == rule.extension) {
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
            &'static lampas_model::capability::VulkanCapabilityRule,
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
            let structure = u32::try_from(rule.feature_structure).unwrap_or(u32::MAX);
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
                        for (index, value) in block.values.iter_mut().enumerate() {
                            if *value != 0 && state.device.get(index).copied().unwrap_or(0) == 0 {
                                *value = 0;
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
                        .retain(|name| name != rule.extension);
                    self.blocks
                        .retain(|block| block.structure_type != structure);
                    self.capability_unavailable(warnings, diagnostics, rule);
                }
            }
        }
    }

    pub fn relax_extensions(
        &mut self,
        available: &[String],
        warnings: &mut Vec<String>,
        diagnostics: &mut Vec<CapabilityDiagnostic>,
    ) {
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
            let feature_structure = u32::try_from(rule.feature_structure).unwrap_or(u32::MAX);
            let needed = self
                .enabled_extensions
                .iter()
                .any(|name| name == rule.extension)
                || self
                    .blocks
                    .iter()
                    .any(|block| block.structure_type == feature_structure);
            if !needed {
                continue;
            }
            let available_rule = available_extension(rule.extension)
                && rule
                    .requires
                    .iter()
                    .all(|dependency| available_extension(dependency));
            if available_rule {
                continue;
            }
            self.enabled_extensions
                .retain(|name| name != rule.extension);
            self.blocks
                .retain(|block| block.structure_type != feature_structure);
            self.capability_unavailable(warnings, diagnostics, rule);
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
                    .any(|name| name == rule.extension)
                    || self
                        .blocks
                        .iter()
                        .any(|block| block.structure_type == feature_structure);
                if needed {
                    self.enabled_extensions
                        .retain(|name| name != rule.extension);
                    self.blocks
                        .retain(|block| block.structure_type != feature_structure);
                    self.capability_unavailable(warnings, diagnostics, rule);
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

    pub fn queues(&self) -> &[DeviceQueue] {
        &self.queues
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

    fn choice(name: &str, kind: vk::PhysicalDeviceType) -> PhysicalDeviceChoice {
        PhysicalDeviceChoice {
            name: name.to_owned(),
            kind,
        }
    }

    fn performance_query_profile(features: Vec<u32>) -> Profile {
        Profile {
            instance_api_version: vk::API_VERSION_1_3,
            device_api_version: vk::API_VERSION_1_3,
            device_flags: 0,
            enabled_extensions: vec![PERFORMANCE_QUERY_EXTENSION.to_owned()],
            instance_extensions: Vec::new(),
            core: vec![0; CORE_WORDS],
            blocks: vec![FeatureBlock::of(
                PERFORMANCE_QUERY_FEATURES,
                "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PERFORMANCE_QUERY_FEATURES_KHR",
                features,
            )],
            queues: Vec::new(),
            reserved_external_compute_queues: None,
            shader_features: Vec::new(),
        }
    }

    #[test]
    fn missing_performance_query_extension_relaxes_extension_and_feature_block() {
        let mut profile = performance_query_profile(vec![1, 0]);
        assert!(profile.performance_query_enabled());
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        profile.relax_extensions(
            &["VK_KHR_swapchain".to_owned()],
            &mut warnings,
            &mut diagnostics,
        );
        assert!(!profile.performance_query_enabled());
        assert!(profile.enabled_extensions.is_empty());
        assert!(profile.blocks.is_empty());
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("VK_KHR_performance_query"))
        );
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].capability, "performance-query");
        assert_eq!(
            diagnostics[0].action,
            lampas_model::capability::CapabilityAction::SkipQueries
        );
        assert!(!performance_query_profile(vec![0, 1]).performance_query_enabled());
        let mut profile = performance_query_profile(vec![1, 1]);
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        profile.relax_extensions(
            &[
                PERFORMANCE_QUERY_EXTENSION.to_owned(),
                "VK_KHR_swapchain".to_owned(),
            ],
            &mut warnings,
            &mut diagnostics,
        );
        assert!(profile.performance_query_enabled());
        assert!(warnings.is_empty());
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn promoted_extensions_fold_into_vulkan13_and_vulkan14_feature_blocks() {
        let mut profile = Profile {
            instance_api_version: API_VERSION_1_4,
            device_api_version: API_VERSION_1_4,
            device_flags: 0,
            enabled_extensions: [
                "VK_KHR_dynamic_rendering",
                "VK_KHR_synchronization2",
                "VK_KHR_maintenance4",
                "VK_KHR_maintenance5",
                "VK_KHR_maintenance6",
                "VK_EXT_host_image_copy",
                "VK_KHR_push_descriptor",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            instance_extensions: vec!["VK_KHR_get_physical_device_properties2".to_owned()],
            core: vec![0; CORE_WORDS],
            blocks: vec![
                FeatureBlock::of(1_000_004_003, "dynamic rendering", vec![1]),
                FeatureBlock::of(1_000_031_407, "synchronization2", vec![1]),
                FeatureBlock::of(1_000_041_300, "maintenance4", vec![1]),
                FeatureBlock::of(1_000_047_000, "maintenance5", vec![1]),
                FeatureBlock::of(1_000_054_500, "maintenance6", vec![1]),
                FeatureBlock::of(1_000_027_000, "host image copy", vec![1]),
            ],
            queues: Vec::new(),
            reserved_external_compute_queues: None,
            shader_features: Vec::new(),
        };
        profile.normalize();
        assert!(profile.enabled_extensions.is_empty());
        assert!(profile.instance_extensions.is_empty());
        let vulkan13 = profile
            .blocks
            .iter()
            .find(|block| block.structure_type == VULKAN13_FEATURES)
            .unwrap();
        assert_eq!(vulkan13.values.get(12).copied(), Some(1));
        assert_eq!(vulkan13.values.get(9).copied(), Some(1));
        assert_eq!(vulkan13.values.get(14).copied(), Some(1));
        let vulkan14 = profile
            .blocks
            .iter()
            .find(|block| block.structure_type == VULKAN14_FEATURES)
            .unwrap();
        assert_eq!(vulkan14.values.get(15).copied(), Some(1));
        assert_eq!(vulkan14.values.get(16).copied(), Some(1));
        assert_eq!(vulkan14.values.get(19).copied(), Some(1));
        assert_eq!(profile.blocks.len(), 2);
    }

    #[test]
    fn promoted_extensions_stay_required_below_their_core_version() {
        let mut profile = Profile {
            instance_api_version: vk::API_VERSION_1_2,
            device_api_version: vk::API_VERSION_1_2,
            device_flags: 0,
            enabled_extensions: vec!["VK_KHR_dynamic_rendering".to_owned()],
            instance_extensions: Vec::new(),
            core: vec![0; CORE_WORDS],
            blocks: vec![FeatureBlock::of(
                1_000_004_003,
                "dynamic rendering",
                vec![1],
            )],
            queues: Vec::new(),
            reserved_external_compute_queues: None,
            shader_features: Vec::new(),
        };
        profile.normalize();
        assert_eq!(profile.enabled_extensions, ["VK_KHR_dynamic_rendering"]);
        assert_eq!(profile.blocks.len(), 1);
        assert_eq!(profile.blocks[0].structure_type, 1_000_004_003);
    }

    #[test]
    fn missing_degradable_extensions_emit_structured_diagnostics() {
        for rule in VULKAN_CAPABILITY_RULES {
            assert!(
                !rule.requirements.is_empty()
                    || rule.extension == "VK_QCOM_elapsed_timer_query"
                    || rule.extension == "VK_NV_ycbcr_image_mipmaps"
            );
            let mut profile = Profile {
                shader_features: Vec::new(),
                instance_api_version: vk::API_VERSION_1_3,
                device_api_version: vk::API_VERSION_1_3,
                device_flags: 0,
                enabled_extensions: vec![rule.extension.to_owned()],
                instance_extensions: Vec::new(),
                core: vec![0; CORE_WORDS],
                blocks: vec![FeatureBlock::of(
                    rule.feature_structure as u32,
                    rule.extension,
                    vec![1],
                )],
                queues: Vec::new(),
                reserved_external_compute_queues: None,
            };
            let mut warnings = Vec::new();
            let mut diagnostics = Vec::new();
            profile.relax_extensions(
                &["VK_KHR_swapchain".to_owned()],
                &mut warnings,
                &mut diagnostics,
            );
            assert!(profile.enabled_extensions.is_empty());
            assert!(profile.blocks.is_empty());
            assert_eq!(diagnostics.len(), 1);
            assert_eq!(diagnostics[0].capability, rule.capability);
            assert_eq!(diagnostics[0].subject, rule.extension);
            assert_eq!(diagnostics[0].action, rule.action);
            assert_eq!(
                diagnostics[0].severity,
                lampas_model::capability::CapabilitySeverity::Warning
            );
            assert_eq!(warnings, vec![diagnostics[0].message.clone()]);
        }
    }

    #[test]
    fn required_shader_capabilities_fail_when_captured_shaders_use_them() {
        for rule in VULKAN_CAPABILITY_RULES {
            if rule.action != CapabilityAction::RequireSupport {
                continue;
            }
            let feature = rule.requirements.first().unwrap().capability;
            let mut profile = Profile {
                instance_api_version: vk::API_VERSION_1_3,
                device_api_version: vk::API_VERSION_1_3,
                device_flags: 0,
                enabled_extensions: vec![rule.extension.to_owned()],
                instance_extensions: Vec::new(),
                core: vec![0; CORE_WORDS],
                blocks: vec![FeatureBlock::of(
                    rule.feature_structure as u32,
                    rule.extension,
                    vec![1],
                )],
                queues: Vec::new(),
                reserved_external_compute_queues: None,
                shader_features: vec![feature.to_owned()],
            };
            let mut warnings = Vec::new();
            let mut diagnostics = Vec::new();
            profile.relax_extensions(
                &["VK_KHR_swapchain".to_owned()],
                &mut warnings,
                &mut diagnostics,
            );
            let diagnostic = diagnostics
                .iter()
                .find(|diagnostic| diagnostic.capability == rule.capability)
                .expect("missing required capability diagnostic");
            assert_eq!(
                diagnostic.severity,
                lampas_model::capability::CapabilitySeverity::Error
            );
            assert!(
                diagnostic.message.contains(rule.extension),
                "{}",
                diagnostic.message
            );
            assert!(profile.enabled_extensions.is_empty());
            assert!(profile.blocks.is_empty());
        }
    }

    #[test]
    fn capability_rules_cover_unique_transitive_dependencies() {
        for (index, rule) in VULKAN_CAPABILITY_RULES.iter().enumerate() {
            assert!(
                VULKAN_CAPABILITY_RULES[..index]
                    .iter()
                    .all(|other| other.extension != rule.extension
                        && other.capability != rule.capability)
            );
            for dependency in rule.requires {
                assert!(
                    vulkan_rule_by_extension(dependency).is_some()
                        || *dependency == "VK_KHR_device_fault",
                    "{} requires unknown rule or external extension {dependency}",
                    rule.extension
                );
                assert_ne!(rule.extension, *dependency);
            }
        }
        fn reaches(
            rule: &lampas_model::capability::VulkanCapabilityRule,
            target: &str,
            visited: &mut Vec<&'static str>,
        ) -> bool {
            if rule.requires.contains(&target) {
                return true;
            }
            if visited.contains(&rule.extension) {
                return false;
            }
            visited.push(rule.extension);
            let reached = rule.requires.iter().any(|dependency| {
                vulkan_rule_by_extension(dependency)
                    .is_some_and(|candidate| reaches(candidate, target, visited))
            });
            visited.pop();
            reached
        }
        for rule in VULKAN_CAPABILITY_RULES {
            for dependency in rule.requires {
                if let Some(candidate) = vulkan_rule_by_extension(dependency) {
                    assert!(
                        !reaches(candidate, rule.extension, &mut Vec::new()),
                        "{} has a dependency cycle through {dependency}",
                        rule.extension
                    );
                }
            }
        }
        let mut profile = Profile {
            instance_api_version: vk::API_VERSION_1_3,
            device_api_version: vk::API_VERSION_1_3,
            device_flags: 0,
            enabled_extensions: vec![
                "VK_KHR_shader_abort".to_owned(),
                "VK_KHR_shader_constant_data".to_owned(),
                "VK_KHR_device_fault".to_owned(),
            ],
            instance_extensions: Vec::new(),
            core: vec![0; CORE_WORDS],
            blocks: vec![
                FeatureBlock::of(
                    lampas_model::capability::VULKAN_CAPABILITY_RULES[1].feature_structure as u32,
                    "shader abort",
                    vec![1],
                ),
                FeatureBlock::of(
                    lampas_model::capability::VULKAN_CAPABILITY_RULES[2].feature_structure as u32,
                    "constant data",
                    vec![1],
                ),
            ],
            queues: Vec::new(),
            reserved_external_compute_queues: None,
            shader_features: Vec::new(),
        };
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        profile.relax_extensions(
            &[
                "VK_KHR_shader_abort".to_owned(),
                "VK_KHR_device_fault".to_owned(),
            ],
            &mut warnings,
            &mut diagnostics,
        );
        assert!(
            profile
                .enabled_extensions
                .iter()
                .all(|extension| extension != "VK_KHR_shader_abort"
                    && extension != "VK_KHR_shader_constant_data")
        );
        assert_eq!(diagnostics.len(), 2);
    }

    #[test]
    fn replicated_composites_and_fma_rules_degrade_by_lowering() {
        for extension in ["VK_EXT_shader_replicated_composites", "VK_KHR_shader_fma"] {
            let rule = vulkan_rule_by_extension(extension).unwrap();
            assert_eq!(rule.action, CapabilityAction::LowerShader);
        }
    }

    #[test]
    fn physical_device_group_assignment_matches_capture_order_and_requires_matching_group() {
        let available = [
            choice("A", vk::PhysicalDeviceType::DISCRETE_GPU),
            choice("B", vk::PhysicalDeviceType::INTEGRATED_GPU),
            choice("C", vk::PhysicalDeviceType::DISCRETE_GPU),
            choice("D", vk::PhysicalDeviceType::INTEGRATED_GPU),
        ];
        let groups = vec![vec![0, 1], vec![2, 3]];
        let target = DeviceTarget {
            devices: vec![Some("D".to_owned()), Some("C".to_owned())],
            primary: 1,
        };
        let mut warnings = Vec::new();
        let assigned = assign_device_groups(&[target], &available, &groups, &mut warnings).unwrap();
        assert_eq!(
            assigned,
            vec![DeviceAssignment {
                members: vec![3, 2],
                primary: 1,
            }]
        );
        assert!(warnings.is_empty(), "{warnings:?}");

        let target = DeviceTarget {
            devices: vec![Some("Missing".to_owned()), Some("C".to_owned())],
            primary: 0,
        };
        let mut warnings = Vec::new();
        let assigned = assign_device_groups(&[target], &available, &groups, &mut warnings).unwrap();
        assert_eq!(assigned[0].members, vec![2, 3]);
        assert!(warnings.iter().any(|warning| warning.contains("Missing")));

        let target = DeviceTarget {
            devices: vec![Some("A".to_owned()), Some("B".to_owned())],
            primary: 0,
        };
        let mut warnings = Vec::new();
        let error = assign_device_groups(&[target], &available, &[vec![0]], &mut warnings)
            .expect_err("a multi-device group needs a matching physical device group");
        assert!(error.to_string().contains("group [A, B]"), "{error}");
    }

    #[test]
    fn physical_device_assignment_matches_exact_names_and_reuses_devices_explicitly() {
        let available = [
            choice("A", vk::PhysicalDeviceType::DISCRETE_GPU),
            choice("B", vk::PhysicalDeviceType::INTEGRATED_GPU),
        ];
        let mut warnings = Vec::new();
        let assigned =
            assign_physical_devices(&[Some("B"), Some("A")], &available, &mut warnings).unwrap();
        assert_eq!(assigned, vec![1, 0]);
        assert!(warnings.is_empty());

        let available = [choice("A", vk::PhysicalDeviceType::DISCRETE_GPU)];
        let mut warnings = Vec::new();
        let assigned =
            assign_physical_devices(&[Some("A"), Some("B")], &available, &mut warnings).unwrap();
        assert_eq!(assigned, vec![0, 0]);
        assert!(warnings.iter().any(|warning| warning.contains("reuses")));
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("B is not available"))
        );

        let available = [
            choice("A", vk::PhysicalDeviceType::DISCRETE_GPU),
            choice("B", vk::PhysicalDeviceType::INTEGRATED_GPU),
        ];
        let mut warnings = Vec::new();
        let assigned =
            assign_physical_devices(&[Some("A"), Some("A")], &available, &mut warnings).unwrap();
        assert_eq!(assigned, vec![0, 0]);
        assert!(warnings.iter().any(|warning| warning.contains("reuses")));
        assert!(
            warnings
                .iter()
                .all(|warning| !warning.contains("is not available"))
        );

        let available = [
            choice("Integrated", vk::PhysicalDeviceType::INTEGRATED_GPU),
            choice("Discrete", vk::PhysicalDeviceType::DISCRETE_GPU),
        ];
        let mut warnings = Vec::new();
        let assigned =
            assign_physical_devices(&[None, Some("Missing")], &available, &mut warnings).unwrap();
        assert_eq!(assigned, vec![1, 0]);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("does not name"))
        );
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("Missing is not available"))
        );
    }

    fn capability_profile(
        extension: &str,
        structure: i32,
        features: Vec<u32>,
        shader_features: &[&str],
    ) -> Profile {
        Profile {
            shader_features: shader_features
                .iter()
                .map(|feature| (*feature).to_owned())
                .collect(),
            instance_api_version: vk::API_VERSION_1_3,
            device_api_version: vk::API_VERSION_1_3,
            device_flags: 0,
            enabled_extensions: vec![extension.to_owned()],
            instance_extensions: Vec::new(),
            core: vec![0; CORE_WORDS],
            blocks: vec![FeatureBlock::of(structure as u32, extension, features)],
            queues: Vec::new(),
            reserved_external_compute_queues: None,
        }
    }

    #[test]
    fn required_feature_bits_clear_unused_fields_and_keep_supported_ones() {
        let rule = vulkan_rule_by_extension("VK_KHR_cooperative_matrix").unwrap();
        let structure = rule.feature_structure;
        let mut profile = capability_profile(
            rule.extension,
            structure,
            vec![1, 1],
            &["CooperativeMatrixKHR"],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        profile.settle_supported_features(
            &[(structure as u32, vec![1, 0])],
            &mut warnings,
            &mut diagnostics,
        );
        assert_eq!(profile.enabled_extensions, [rule.extension]);
        assert_eq!(profile.blocks.len(), 1);
        assert_eq!(profile.blocks[0].values, vec![1, 0]);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].severity,
            lampas_model::capability::CapabilitySeverity::Warning
        );
        assert_eq!(diagnostics[0].capability, rule.capability);
        assert_eq!(warnings, vec![diagnostics[0].message.clone()]);
    }

    #[test]
    fn required_feature_bits_fail_when_used_capability_is_unsupported() {
        let rule = vulkan_rule_by_extension("VK_KHR_cooperative_matrix").unwrap();
        let structure = rule.feature_structure;
        let mut profile = capability_profile(
            rule.extension,
            structure,
            vec![1, 0],
            &["CooperativeMatrixKHR"],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        profile.settle_supported_features(
            &[(structure as u32, vec![0, 0])],
            &mut warnings,
            &mut diagnostics,
        );
        assert!(profile.enabled_extensions.is_empty());
        assert!(profile.blocks.is_empty());
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].severity,
            lampas_model::capability::CapabilitySeverity::Error
        );
        assert_eq!(
            diagnostics[0].requirement,
            lampas_model::capability::CapabilityRequirement::Required
        );
        assert!(diagnostics[0].message.contains(rule.extension));
    }

    #[test]
    fn required_feature_bits_accept_alternative_backing_fields() {
        let rule = vulkan_rule_by_extension("VK_EXT_shader_ocp_microscaling_types").unwrap();
        let structure = rule.feature_structure;
        let mut profile = capability_profile(
            rule.extension,
            structure,
            vec![0, 1, 0, 0],
            &["BitcastExtractEXT"],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        profile.settle_supported_features(
            &[(structure as u32, vec![0, 1, 0, 0])],
            &mut warnings,
            &mut diagnostics,
        );
        assert_eq!(profile.enabled_extensions, [rule.extension]);
        assert_eq!(profile.blocks[0].values, vec![0, 1, 0, 0]);
        assert!(warnings.is_empty());
        assert!(diagnostics.is_empty());

        let mut unsupported = capability_profile(
            rule.extension,
            structure,
            vec![0, 1, 0, 0],
            &["BitcastExtractEXT"],
        );
        let mut warnings = Vec::new();
        let mut diagnostics = Vec::new();
        unsupported.settle_supported_features(
            &[(structure as u32, vec![0, 0, 0, 0])],
            &mut warnings,
            &mut diagnostics,
        );
        assert!(unsupported.enabled_extensions.is_empty());
        assert_eq!(
            diagnostics[0].severity,
            lampas_model::capability::CapabilitySeverity::Error
        );
    }
}
