use std::collections::BTreeMap;
use std::ffi::CStr;

use ash::vk::{self, Handle};
use godray_frame::Capture;
use godray_model::capability::{CapabilityDiagnostic, CapabilitySeverity};
use godray_model::vulkan::{FeatureBlock, SamplerCustomBorderColor};

use crate::device::{DevicePlan, Profile, Requirements};
use crate::error::{Error, check};

const BUFFER_DEVICE_ADDRESS_ALIGNMENT_ALLOCATE_INFO_VALVE: i32 = 1_000_709_002;

#[repr(C)]
struct BufferDeviceAddressAlignmentAllocateInfoValve {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    alignment: u32,
}

struct BorderColorTable {
    registered: BTreeMap<u32, ([u32; 4], u32)>,
    private: BTreeMap<u32, ([u32; 4], u32)>,
    private_by_color: BTreeMap<([u32; 4], u32), u32>,
    explicit_indices: std::collections::BTreeSet<u32>,
    next_private: u32,
    private_limit: u32,
}

pub struct Realm {
    pub device: ash::Device,
    pub physical: vk::PhysicalDevice,
    pub acceleration: ash::khr::acceleration_structure::Device,
    pub ray_tracing: ash::khr::ray_tracing_pipeline::Device,
    pub nv_ray_tracing: ash::nv::ray_tracing::Device,
    pub device_address: Option<vk::PFN_vkGetBufferDeviceAddress>,
    pub indirect: crate::indirect::Device,
    pub timeline_commands: Option<crate::transfer::TimelineCommands>,
    pub queues: BTreeMap<u32, vk::Queue>,
    pub family_queues: BTreeMap<u32, vk::Queue>,
    pub pools: BTreeMap<u32, vk::CommandPool>,
    pub upload_family: Option<u32>,
    pub optional: crate::context::OptionalCommands,
    pub pipeline_cache: vk::PipelineCache,
    pub host_pointer_alignment: Option<u64>,
    pub ray_tracing_base_alignment: u64,
    pub external_compute_queue_data_size: u32,
    pub memory_properties: vk::PhysicalDeviceMemoryProperties,
    pub buffer_image_granularity: u64,
    pub timestamp_period: f32,
    pub timestamp_valid_bits: BTreeMap<u32, u32>,
    pub queue_family_flags: BTreeMap<u32, vk::QueueFlags>,
    pub separate_depth_stencil_layouts: bool,
    pub memory_requirements2: bool,
    pub render_pass2: bool,
    pub device_index: usize,
    pub device_api_version: u32,
    pub name: String,
    pub format_capabilities: crate::device::FormatCapabilities,
    pub extensions: Vec<String>,
    pub feature_blocks: Vec<FeatureBlock>,
    pub capabilities: Vec<CapabilityDiagnostic>,
    pub warnings: Vec<String>,
    performance_query_available: std::sync::atomic::AtomicBool,
    border_colors: std::sync::Mutex<BorderColorTable>,
}

impl Realm {
    pub fn create(
        entry: &ash::Entry,
        instance: &ash::Instance,
        capture: &Capture,
        device_index: usize,
        requirements: Requirements,
        warnings: &mut Vec<String>,
    ) -> Result<Self, Error> {
        let plan = DevicePlan::of(capture, device_index)?;
        let (devices, choices) = crate::device::enumerate_physical_choices(instance)?;
        let target = plan.target();
        let groups = if target.devices.len() > 1 {
            crate::device::enumerate_physical_groups(instance, &devices)?
        } else {
            Vec::new()
        };
        let assigned = crate::device::assign_device_groups(&[target], &choices, &groups, warnings)?;
        let selected: Vec<vk::PhysicalDevice> = assigned[0]
            .members
            .iter()
            .map(|position| devices[*position])
            .collect();
        let realm = Self::create_planned(
            entry,
            instance,
            &plan,
            &selected,
            assigned[0].primary,
            requirements,
        )?;
        warnings.extend(realm.warnings.iter().cloned());
        Ok(realm)
    }

    pub fn create_planned(
        entry: &ash::Entry,
        instance: &ash::Instance,
        plan: &DevicePlan,
        physical_devices: &[vk::PhysicalDevice],
        primary: usize,
        requirements: Requirements,
    ) -> Result<Self, Error> {
        let Some(&physical) = physical_devices.get(primary) else {
            return Err(Error::NoPhysicalDevice);
        };
        if physical_devices.is_empty() || primary >= physical_devices.len() {
            return Err(Error::NoPhysicalDevice);
        }
        let device_index = plan.device_index;
        let mut profile = plan.profile.clone();
        if requirements.probe_features {
            profile.require_probe_features();
        }
        if requirements.profile_counters {
            profile.require_pipeline_statistics_query();
        }
        if requirements.logic_op {
            profile.require_logic_op();
        }
        if requirements.depth_bounds {
            profile.require_depth_bounds();
        }
        if requirements.rasterizer_discard {
            profile.require_dynamic_rasterizer_discard();
        }
        profile.require_timeline_semaphore();
        trace(&format!("device {device_index} physical selected"));
        let properties = unsafe { instance.get_physical_device_properties(physical) };
        let name = unsafe { CStr::from_ptr(properties.device_name.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        trace(&format!("device {name}"));
        if profile.device_api_version() > properties.api_version {
            return Err(Error::CaptureApiVersion {
                captured: version_text(profile.device_api_version()),
                available: version_text(properties.api_version),
            });
        }
        let mut feature_warnings = Vec::new();
        let mut capability_diagnostics = Vec::new();
        let available: Vec<String> =
            unsafe { instance.enumerate_device_extension_properties(physical) }
                .map_err(|source| Error::Vulkan {
                    call: "vkEnumerateDeviceExtensionProperties",
                    source,
                })?
                .iter()
                .map(|extension| {
                    unsafe { CStr::from_ptr(extension.extension_name.as_ptr()) }
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
        profile.relax_extensions(
            &available,
            &mut feature_warnings,
            &mut capability_diagnostics,
        );
        profile.relax_features(
            entry,
            instance,
            physical,
            &mut feature_warnings,
            &mut capability_diagnostics,
        )?;
        let errors: Vec<&str> = capability_diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == CapabilitySeverity::Error)
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        if !errors.is_empty() {
            return Err(Error::UnsupportedCapability(errors.join("; ")));
        }
        let unsupported = profile.missing_features(entry, instance, physical)?;
        if !unsupported.is_empty() {
            return Err(Error::UnsupportedFeatures {
                features: unsupported.join(", "),
            });
        }
        for &member in physical_devices {
            if member.as_raw() == physical.as_raw() {
                continue;
            }
            let unsupported = profile.missing_features(entry, instance, member)?;
            if !unsupported.is_empty() {
                return Err(Error::UnsupportedFeatures {
                    features: unsupported.join(", "),
                });
            }
        }
        let enabled_extensions = profile.extensions(&available)?;
        let format_capabilities = crate::device::supported_format_capabilities(instance, physical);
        let family_properties =
            unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let queue_priorities: Vec<Vec<f32>> = profile
            .queues()
            .iter()
            .map(|queue| profile.queue_priorities(queue))
            .collect();
        let mut create_infos: Vec<vk::DeviceQueueCreateInfo<'_>> =
            Vec::with_capacity(profile.queues().len());
        let mut families: BTreeMap<u32, u32> = BTreeMap::new();
        let mut queue_flags: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for (queue_index, queue) in profile.queues().iter().enumerate() {
            let available = family_properties
                .get(queue.index as usize)
                .map(|properties| properties.queue_count);
            let Some(available) = available else {
                return Err(Error::MissingQueueFamily(queue.index));
            };
            let previous = families.get(&queue.index).copied().unwrap_or(0);
            let total = previous
                .checked_add(queue.queue_count())
                .ok_or(Error::MissingQueueFamily(queue.index))?;
            if total > available {
                return Err(Error::MissingQueueFamily(queue.index));
            }
            for local in 0..queue.queue_count() {
                queue_flags.insert((queue.index, previous + local), queue.flags);
            }
            let priorities = &queue_priorities[queue_index];
            let mut create = vk::DeviceQueueCreateInfo::default()
                .queue_family_index(queue.index)
                .flags(vk::DeviceQueueCreateFlags::from_raw(queue.flags));
            create.queue_count = queue.queue_count();
            if !priorities.is_empty() {
                create.p_queue_priorities = priorities.as_ptr();
            }
            create_infos.push(create);
            families.insert(queue.index, total);
        }
        for info in &plan.queues {
            if families
                .get(&info.family)
                .is_none_or(|count| info.index >= *count)
            {
                return Err(Error::MissingQueue(info.id));
            }
        }
        if families.is_empty() {
            return Err(Error::NoQueue);
        }
        let upload_family = families.keys().copied().find(|family| {
            family_properties[*family as usize]
                .queue_flags
                .contains(vk::QueueFlags::GRAPHICS)
        });
        let host_pointer_alignment = if enabled_extensions
            .iter()
            .any(|name| name == "VK_EXT_external_memory_host")
        {
            Some(query_host_pointer_alignment(entry, instance, physical)?)
        } else {
            None
        };
        let custom_border_color_limit = if enabled_extensions
            .iter()
            .any(|name| name == "VK_EXT_custom_border_color")
        {
            query_custom_border_color_limit(entry, instance, physical)?
        } else {
            0
        };
        let ray_tracing_base_alignment = if enabled_extensions
            .iter()
            .any(|name| name == "VK_KHR_ray_tracing_pipeline")
        {
            query_ray_tracing_base_alignment(entry, instance, physical, true)?
        } else if enabled_extensions
            .iter()
            .any(|name| name == "VK_NV_ray_tracing")
        {
            query_ray_tracing_base_alignment(entry, instance, physical, false)?
        } else {
            1
        };
        let external_compute_queue_data_size = if enabled_extensions
            .iter()
            .any(|name| name == "VK_NV_external_compute_queue")
        {
            query_external_compute_queue_data_size(entry, instance, physical)?
        } else {
            0
        };
        let enabled_extension_names: Vec<std::ffi::CString> = enabled_extensions
            .iter()
            .map(|name| crate::context::c_string(name))
            .collect::<Result<_, Error>>()?;
        let enabled_extension_pointers: Vec<*const std::ffi::c_char> = enabled_extension_names
            .iter()
            .map(|extension| extension.as_ptr())
            .collect();
        let mut chain = profile.chain();
        let mut external_compute = profile
            .reserved_external_compute_queues()
            .map(|reserved| {
                godray_model::vulkan::external_compute::ExternalComputeQueueDeviceCreateInfoNv {
                    s_type: godray_model::vulkan::external_compute::STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV,
                    p_next: std::ptr::null(),
                    reserved_external_queues: reserved,
                }
            });
        let feature_head = chain.head();
        let mut device_group = if physical_devices.len() > 1 || plan.device_group {
            Some(vk::DeviceGroupDeviceCreateInfo::default().physical_devices(physical_devices))
        } else {
            None
        };
        let mut head = feature_head;
        let has_extension =
            |name: &str| enabled_extensions.iter().any(|candidate| candidate == name);
        let mut application_parameters = Vec::new();
        if has_extension("VK_EXT_application_parameters") {
            for parameter in &profile.device_create_options().application_parameters {
                let node = Box::new(godray_model::vulkan::creation::ApplicationParametersExt {
                    s_type:
                        godray_model::vulkan::creation::STRUCTURE_TYPE_APPLICATION_PARAMETERS_EXT,
                    p_next: head,
                    vendor_id: parameter.vendor_id,
                    device_id: parameter.device_id,
                    key: parameter.key,
                    value: parameter.value,
                });
                head = std::ptr::from_ref(node.as_ref()).cast();
                application_parameters.push(node);
            }
        }
        let mut overallocation = profile
            .device_create_options()
            .memory_overallocation_behavior
            .filter(|_| has_extension("VK_AMD_memory_overallocation_behavior"))
            .map(|behavior| {
                Box::new(
                    godray_model::vulkan::creation::DeviceMemoryOverallocationCreateInfoAmd {
                        s_type: godray_model::vulkan::creation::STRUCTURE_TYPE_DEVICE_MEMORY_OVERALLOCATION_CREATE_INFO_AMD,
                        p_next: std::ptr::null(),
                        overallocation_behavior: behavior as i32,
                    },
                )
            });
        let mut shader_core = profile
            .device_create_options()
            .shader_core_count
            .filter(|_| has_extension("VK_ARM_scheduling_controls"))
            .map(|count| {
                Box::new(
                    godray_model::vulkan::creation::DeviceQueueShaderCoreControlCreateInfoArm {
                        s_type: godray_model::vulkan::creation::STRUCTURE_TYPE_DEVICE_QUEUE_SHADER_CORE_CONTROL_CREATE_INFO_ARM,
                        p_next: std::ptr::null(),
                        shader_core_count: count,
                    },
                )
            });
        let private_data_supported = profile.device_api_version() >= vk::API_VERSION_1_3
            || has_extension("VK_EXT_private_data");
        let mut private_data = profile
            .device_create_options()
            .private_data_slot_request_count
            .filter(|_| private_data_supported)
            .map(|count| {
                Box::new(
                    godray_model::vulkan::creation::DevicePrivateDataCreateInfo {
                        s_type: godray_model::vulkan::creation::STRUCTURE_TYPE_DEVICE_PRIVATE_DATA_CREATE_INFO,
                        p_next: std::ptr::null(),
                        private_data_slot_request_count: count,
                    },
                )
            });
        let mut pipeline_binary_cache = profile
            .device_create_options()
            .pipeline_binary_disable_internal_cache
            .filter(|_| has_extension("VK_KHR_pipeline_binary"))
            .map(|disable| {
                Box::new(
                    godray_model::vulkan::creation::DevicePipelineBinaryInternalCacheControlKhr {
                        s_type: godray_model::vulkan::creation::STRUCTURE_TYPE_DEVICE_PIPELINE_BINARY_INTERNAL_CACHE_CONTROL_KHR,
                        p_next: std::ptr::null(),
                        disable_internal_cache: u32::from(disable),
                    },
                )
            });
        let mut performance_reservation = profile
            .device_create_options()
            .performance_query_reservation
            .filter(|_| has_extension("VK_KHR_performance_query"))
            .map(|count| {
                Box::new(
                    godray_model::vulkan::creation::PerformanceQueryReservationInfoKhr {
                        s_type: godray_model::vulkan::creation::STRUCTURE_TYPE_PERFORMANCE_QUERY_RESERVATION_INFO_KHR,
                        p_next: std::ptr::null(),
                        max_performance_queries_per_pool: count,
                    },
                )
            });
        if let Some(node) = overallocation.as_mut() {
            node.p_next = head;
            head = std::ptr::from_ref(node.as_ref()).cast();
        }
        if let Some(node) = shader_core.as_mut() {
            node.p_next = head;
            head = std::ptr::from_ref(node.as_ref()).cast();
        }
        if let Some(node) = private_data.as_mut() {
            node.p_next = head;
            head = std::ptr::from_ref(node.as_ref()).cast();
        }
        if let Some(node) = pipeline_binary_cache.as_mut() {
            node.p_next = head;
            head = std::ptr::from_ref(node.as_ref()).cast();
        }
        if let Some(node) = performance_reservation.as_mut() {
            node.p_next = head;
            head = std::ptr::from_ref(node.as_ref()).cast();
        }
        if let Some(info) = external_compute.as_mut() {
            info.p_next = head;
            head = std::ptr::from_ref(info).cast();
        }
        if let Some(group) = device_group.as_mut() {
            group.p_next = head;
            head = std::ptr::from_ref(group).cast();
        }
        let mut create_info = vk::DeviceCreateInfo::default()
            .flags(vk::DeviceCreateFlags::from_raw(profile.device_flags()))
            .queue_create_infos(&create_infos)
            .enabled_extension_names(&enabled_extension_pointers);
        create_info.p_next = head;
        trace(&format!(
            "creating device {device_index} extensions [{}] features [{}] queues [{}]",
            profile.enabled_extensions().join(","),
            profile
                .feature_blocks()
                .iter()
                .map(|block| block.structure_type.to_string())
                .collect::<Vec<_>>()
                .join(","),
            profile
                .queues()
                .iter()
                .map(|queue| format!(
                    "family={} count={} flags={:#x}",
                    queue.index,
                    queue.queue_count(),
                    queue.flags
                ))
                .collect::<Vec<_>>()
                .join(";")
        ));
        let device =
            unsafe { instance.create_device(physical, &create_info, None) }.map_err(|source| {
                Error::Vulkan {
                    call: "vkCreateDevice",
                    source,
                }
            })?;
        trace("device created");
        match Self::fill(
            instance,
            plan,
            device_index,
            device,
            physical,
            &properties,
            &family_properties,
            &profile,
            &families,
            &queue_flags,
            upload_family,
            name,
            host_pointer_alignment,
            custom_border_color_limit,
            ray_tracing_base_alignment,
            external_compute_queue_data_size,
        ) {
            Ok(mut realm) => {
                realm.format_capabilities = format_capabilities;
                realm.warnings = feature_warnings;
                realm.capabilities = capability_diagnostics;
                Ok(realm)
            }
            Err(error) => Err(error),
        }
    }

    fn fill(
        instance: &ash::Instance,
        plan: &DevicePlan,
        device_index: usize,
        device: ash::Device,
        physical: vk::PhysicalDevice,
        properties: &vk::PhysicalDeviceProperties,
        family_properties: &[vk::QueueFamilyProperties],
        profile: &Profile,
        families: &BTreeMap<u32, u32>,
        queue_flags: &BTreeMap<(u32, u32), u32>,
        upload_family: Option<u32>,
        name: String,
        host_pointer_alignment: Option<u64>,
        custom_border_color_limit: u32,
        ray_tracing_base_alignment: u64,
        external_compute_queue_data_size: u32,
    ) -> Result<Self, Error> {
        let cleanup = |device: &ash::Device| unsafe {
            device.destroy_device(None);
        };
        let pipeline_cache = match check("vkCreatePipelineCache", unsafe {
            device.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(), None)
        }) {
            Ok(cache) => cache,
            Err(error) => {
                cleanup(&device);
                return Err(error);
            }
        };
        let mut queues = BTreeMap::new();
        let mut family_queues = BTreeMap::new();
        for (family, count) in families {
            for index in 0..*count {
                let flags = queue_flags.get(&(*family, index)).copied().unwrap_or(0);
                let queue = unsafe {
                    if flags == 0 {
                        device.get_device_queue(*family, index)
                    } else {
                        device.get_device_queue2(
                            &vk::DeviceQueueInfo2::default()
                                .flags(vk::DeviceQueueCreateFlags::from_raw(flags))
                                .queue_family_index(*family)
                                .queue_index(index),
                        )
                    }
                };
                family_queues.entry(*family).or_insert(queue);
                if let Some(id) = plan
                    .queues
                    .iter()
                    .find(|info| info.family == *family && info.index == index)
                    .map(|info| info.id)
                {
                    queues.insert(id, queue);
                }
            }
        }
        let mut pools = BTreeMap::new();
        for family in families.keys() {
            let pool_info = vk::CommandPoolCreateInfo::default()
                .queue_family_index(*family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
            let pool = match check("vkCreateCommandPool", unsafe {
                device.create_command_pool(&pool_info, None)
            }) {
                Ok(pool) => pool,
                Err(error) => {
                    unsafe {
                        device.destroy_pipeline_cache(pipeline_cache, None);
                        for pool in pools.values() {
                            device.destroy_command_pool(*pool, None);
                        }
                    }
                    cleanup(&device);
                    return Err(error);
                }
            };
            pools.insert(*family, pool);
        }
        trace("command pools created");
        let optional = load_optional(instance, device.handle());
        let memory_properties = unsafe { instance.get_physical_device_memory_properties(physical) };
        let buffer_image_granularity = properties.limits.buffer_image_granularity.max(1);
        let timestamp_period = properties.limits.timestamp_period;
        let timestamp_valid_bits: BTreeMap<u32, u32> = families
            .keys()
            .map(|family| {
                (
                    *family,
                    family_properties[*family as usize].timestamp_valid_bits,
                )
            })
            .collect();
        let queue_family_flags: BTreeMap<u32, vk::QueueFlags> = families
            .keys()
            .map(|family| (*family, family_properties[*family as usize].queue_flags))
            .collect();
        let acceleration = ash::khr::acceleration_structure::Device::new(instance, &device);
        let ray_tracing = ash::khr::ray_tracing_pipeline::Device::new(instance, &device);
        let nv_ray_tracing = ash::nv::ray_tracing::Device::new(instance, &device);
        let indirect = crate::indirect::Device::load(instance, &device);
        let device_address =
            command_pointer(instance, device.handle(), c"vkGetBufferDeviceAddressKHR")
                .or_else(|| command_pointer(instance, device.handle(), c"vkGetBufferDeviceAddress"))
                .map(|pointer| unsafe { std::mem::transmute(pointer) });
        let timeline_commands = command_pointer(instance, device.handle(), c"vkWaitSemaphores")
            .or_else(|| command_pointer(instance, device.handle(), c"vkWaitSemaphoresKHR"))
            .and_then(|wait| {
                command_pointer(instance, device.handle(), c"vkGetSemaphoreCounterValue")
                    .or_else(|| {
                        command_pointer(instance, device.handle(), c"vkGetSemaphoreCounterValueKHR")
                    })
                    .map(|counter| (wait, counter))
            })
            .map(|(wait, counter)| crate::transfer::TimelineCommands {
                wait: unsafe {
                    std::mem::transmute::<
                        unsafe extern "system" fn(),
                        crate::transfer::FnWaitSemaphores,
                    >(wait)
                },
                counter: unsafe {
                    std::mem::transmute::<
                        unsafe extern "system" fn(),
                        crate::transfer::FnGetSemaphoreCounterValue,
                    >(counter)
                },
            });
        Ok(Self {
            device,
            physical,
            acceleration,
            ray_tracing,
            nv_ray_tracing,
            device_address,
            indirect,
            timeline_commands,
            queues,
            family_queues,
            pools,
            upload_family,
            optional,
            pipeline_cache,
            host_pointer_alignment,
            ray_tracing_base_alignment,
            external_compute_queue_data_size,
            memory_properties,
            buffer_image_granularity,
            timestamp_period,
            timestamp_valid_bits,
            queue_family_flags,
            separate_depth_stencil_layouts: profile.separate_depth_stencil_layouts(),
            memory_requirements2: profile.memory_requirements2(),
            render_pass2: profile.render_pass2(),
            device_index,
            device_api_version: profile.device_api_version(),
            name,
            format_capabilities: crate::device::FormatCapabilities::default(),
            extensions: profile.enabled_extensions().to_vec(),
            feature_blocks: profile.feature_blocks().to_vec(),
            capabilities: Vec::new(),
            warnings: Vec::new(),
            performance_query_available: std::sync::atomic::AtomicBool::new(
                profile.performance_query_enabled(),
            ),
            border_colors: std::sync::Mutex::new(BorderColorTable {
                registered: BTreeMap::new(),
                private: BTreeMap::new(),
                private_by_color: BTreeMap::new(),
                explicit_indices: std::collections::BTreeSet::new(),
                next_private: 0,
                private_limit: custom_border_color_limit,
            }),
        })
    }

    pub fn plan_private_custom_border_colors(&self, explicit: &std::collections::BTreeSet<u32>) {
        let mut table = self
            .border_colors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table.explicit_indices = explicit.clone();
        table.next_private = 0;
    }

    fn register_custom_border_color_raw(
        &self,
        index: u32,
        color: &SamplerCustomBorderColor,
    ) -> Result<(), Error> {
        let register = self
            .optional
            .register_custom_border_color
            .ok_or(Error::MissingExtension(
                "vkRegisterCustomBorderColorEXT, which replay needs for descriptor heap custom border colors",
            ))?;
        let info = vk::SamplerCustomBorderColorCreateInfoEXT::default()
            .custom_border_color(vk::ClearColorValue {
                uint32: color.color,
            })
            .format(vk::Format::from_raw(color.format as i32));
        let mut requested = index;
        let result = unsafe { register(self.device.handle(), &info, vk::TRUE, &mut requested) };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkRegisterCustomBorderColorEXT",
                source: result,
            });
        }
        if requested != index {
            return Err(Error::UnsupportedCapture(format!(
                "replay requested custom border color index {index}, but the device registered it at {requested} instead"
            )));
        }
        Ok(())
    }

    fn unregister_custom_border_color_raw(&self, index: u32) -> Result<(), Error> {
        let unregister = self
            .optional
            .unregister_custom_border_color
            .ok_or(Error::MissingExtension(
                "vkUnregisterCustomBorderColorEXT, which replay needs to replace a registered custom border color",
            ))?;
        unsafe { unregister(self.device.handle(), index) };
        Ok(())
    }

    pub fn private_custom_border_color_index(
        &self,
        color: &SamplerCustomBorderColor,
    ) -> Result<u32, Error> {
        let key = (color.color, color.format);
        let mut table = self
            .border_colors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = table.private_by_color.get(&key) {
            return Ok(*index);
        }
        while table.explicit_indices.contains(&table.next_private) {
            table.next_private =
                table
                    .next_private
                    .checked_add(1)
                    .ok_or(Error::UnsupportedCapture(
                        "replay overflowed the custom border color index range".to_owned(),
                    ))?;
        }
        let index = table.next_private;
        if index >= table.private_limit {
            return Err(Error::UnsupportedCapture(format!(
                "replay exhausted the captured device's {limit} custom border color slot(s) while rebuilding implicit sampler border colors at index {index}",
                limit = table.private_limit
            )));
        }
        self.register_custom_border_color_raw(index, color)?;
        table.next_private = index.checked_add(1).ok_or(Error::UnsupportedCapture(
            "replay overflowed the custom border color index range".to_owned(),
        ))?;
        table.registered.insert(index, key);
        table.private.insert(index, key);
        table.private_by_color.insert(key, index);
        Ok(index)
    }

    pub fn sync_custom_border_colors(
        &self,
        explicit: &BTreeMap<u32, SamplerCustomBorderColor>,
    ) -> Result<(), Error> {
        let mut table = self
            .border_colors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut desired = table.private.clone();
        for (index, color) in explicit {
            let key = (color.color, color.format);
            if let Some(private) = table.private.get(index)
                && *private != key
            {
                return Err(Error::UnsupportedCapture(format!(
                    "replay tried to register captured custom border color index {index} over its private implicit sampler index with a different value"
                )));
            }
            desired.insert(*index, key);
        }
        let removals: Vec<u32> = table
            .registered
            .iter()
            .filter_map(|(index, current)| (desired.get(index) != Some(current)).then_some(*index))
            .collect();
        for index in removals {
            self.unregister_custom_border_color_raw(index)?;
            table.registered.remove(&index);
        }
        let additions: Vec<(u32, ([u32; 4], u32))> = desired
            .iter()
            .filter_map(|(index, key)| {
                (table.registered.get(index) != Some(key)).then_some((*index, *key))
            })
            .collect();
        for (index, key) in additions {
            let color = SamplerCustomBorderColor {
                color: key.0,
                format: key.1,
            };
            self.register_custom_border_color_raw(index, &color)?;
            table.registered.insert(index, key);
        }
        Ok(())
    }

    pub fn queue(&self, id: u32) -> Result<vk::Queue, Error> {
        self.queues.get(&id).copied().ok_or(Error::MissingQueue(id))
    }

    pub fn upload_queue(&self, capture: &Capture, frame: u32) -> Result<(vk::Queue, u32), Error> {
        let selected = capture
            .frame_ops_for(frame)
            .filter_map(|operation| match operation {
                godray_frame::FrameOp::Submit(submission) => Some(submission.queue),
                _ => None,
            })
            .find(|queue| {
                capture
                    .queues
                    .get(queue)
                    .is_some_and(|info| info.device as usize == self.device_index)
            })
            .or_else(|| {
                capture
                    .queues
                    .iter()
                    .find(|(_, info)| info.device as usize == self.device_index)
                    .map(|(id, _)| *id)
            })
            .ok_or(Error::NoQueue)?;
        let selected_family = capture
            .queues
            .get(&selected)
            .map(|info| info.family)
            .ok_or(Error::MissingQueue(selected))?;
        let family = match self.upload_family {
            Some(family) => family,
            None => selected_family,
        };
        let id = if selected_family == family {
            selected
        } else {
            capture
                .queues
                .iter()
                .find(|(_, info)| {
                    info.device as usize == self.device_index && info.family == family
                })
                .map(|(id, _)| *id)
                .ok_or(Error::MissingQueueFamily(family))?
        };
        Ok((self.queue(id)?, family))
    }

    pub fn pool(&self, family: u32) -> Result<vk::CommandPool, Error> {
        self.pools
            .get(&family)
            .copied()
            .ok_or(Error::MissingQueueFamily(family))
    }

    pub fn one_shot<E>(
        &self,
        queue: vk::Queue,
        family: u32,
        record: impl FnOnce(vk::CommandBuffer) -> Result<(), E>,
    ) -> Result<Result<(), E>, Error> {
        let pool = self.pool(family)?;
        let allocate = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let buffers = check("vkAllocateCommandBuffers", unsafe {
            self.device.allocate_command_buffers(&allocate)
        })?;
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        check("vkBeginCommandBuffer", unsafe {
            self.device.begin_command_buffer(buffers[0], &begin)
        })?;
        let recorded = record(buffers[0]);
        if let Err(error) = recorded {
            unsafe {
                let _ = self.device.end_command_buffer(buffers[0]);
                self.device.free_command_buffers(pool, &buffers);
            }
            return Ok(Err(error));
        }
        check("vkEndCommandBuffer", unsafe {
            self.device.end_command_buffer(buffers[0])
        })?;
        let submit = vk::SubmitInfo::default().command_buffers(&buffers);
        let fence = check("vkCreateFence", unsafe {
            self.device
                .create_fence(&vk::FenceCreateInfo::default(), None)
        })?;
        if let Err(source) = unsafe { self.device.queue_submit(queue, &[submit], fence) } {
            unsafe {
                self.device.destroy_fence(fence, None);
                self.device.free_command_buffers(pool, &buffers);
            }
            return Err(Error::Vulkan {
                call: "vkQueueSubmit",
                source,
            });
        }
        let waited = unsafe { self.device.wait_for_fences(&[fence], true, 10_000_000_000) };
        unsafe {
            self.device.destroy_fence(fence, None);
        }
        check("vkWaitForFences", waited)?;
        unsafe {
            self.device.free_command_buffers(pool, &buffers);
        }
        Ok(Ok(()))
    }

    pub fn find_memory_type(
        &self,
        bits: u32,
        required: vk::MemoryPropertyFlags,
        preferred: vk::MemoryPropertyFlags,
    ) -> Option<u32> {
        let candidates = self.memory_properties.memory_types
            [..self.memory_properties.memory_type_count as usize]
            .iter()
            .enumerate()
            .filter(|(index, _)| bits & (1 << index) != 0)
            .filter(|(_, memory)| memory.property_flags.contains(required))
            .map(|(index, memory)| (index as u32, memory.property_flags));
        candidates
            .clone()
            .find(|(_, flags)| flags.contains(preferred))
            .or_else(|| candidates.into_iter().next())
            .map(|(index, _)| index)
    }

    pub fn memory_type_flags(&self, index: u32) -> vk::MemoryPropertyFlags {
        self.memory_properties.memory_types[index as usize].property_flags
    }

    pub fn has_memory_type(&self, index: u32) -> bool {
        index < self.memory_properties.memory_type_count
    }

    pub fn acceleration_device(
        &self,
        instance: &ash::Instance,
    ) -> ash::khr::acceleration_structure::Device {
        ash::khr::acceleration_structure::Device::new(instance, &self.device)
    }

    pub fn buffer_address(
        &self,
        info: &vk::BufferDeviceAddressInfo<'_>,
    ) -> Result<vk::DeviceAddress, Error> {
        let address_of = self.device_address.ok_or(Error::MissingDeviceAddress)?;
        Ok(unsafe { address_of(self.device.handle(), info) })
    }

    pub fn allocate_memory(
        &self,
        size: u64,
        memory_type: u32,
        dedicated: Option<vk::MemoryDedicatedAllocateInfo<'_>>,
        device_address: bool,
    ) -> Result<vk::DeviceMemory, Error> {
        self.allocate_memory_with(
            size,
            memory_type,
            dedicated,
            device_address,
            None,
            None,
            None,
            0,
            0,
        )
    }

    pub fn allocate_memory_tensor_dedicated(
        &self,
        size: u64,
        memory_type: u32,
        tensor: u64,
        device_address: bool,
    ) -> Result<vk::DeviceMemory, Error> {
        self.allocate_memory_with(
            size,
            memory_type,
            None,
            device_address,
            None,
            Some(tensor),
            None,
            0,
            0,
        )
    }

    pub fn allocate_memory_with(
        &self,
        size: u64,
        memory_type: u32,
        dedicated: Option<vk::MemoryDedicatedAllocateInfo<'_>>,
        device_address: bool,
        external: Option<crate::external::Allocation>,
        tensor_dedicated: Option<u64>,
        address_alignment: Option<u32>,
        allocation_flags: u32,
        device_mask: u32,
    ) -> Result<vk::DeviceMemory, Error> {
        let mut allocation_flags = allocation_flags;
        if allocation_flags & godray_model::vulkan::object::MEMORY_ALLOCATE_ZERO_INITIALIZE_BIT_EXT
            != 0
            && !self.has_extension("VK_EXT_zero_initialize_device_memory")
        {
            allocation_flags &=
                !godray_model::vulkan::object::MEMORY_ALLOCATE_ZERO_INITIALIZE_BIT_EXT;
        }
        let address_alignment = address_alignment
            .filter(|_| self.has_extension("VK_VALVE_buffer_device_address_allocation_alignment"));
        let needs_device_address = device_address || address_alignment.is_some();
        let effective_flags = allocation_flags
            | if needs_device_address {
                vk::MemoryAllocateFlags::DEVICE_ADDRESS.as_raw()
            } else {
                0
            };
        let mut flags = vk::MemoryAllocateFlagsInfo::default()
            .flags(vk::MemoryAllocateFlags::from_raw(effective_flags))
            .device_mask(device_mask);
        let mut dedicated = dedicated;
        let mut tensor_dedicated = tensor_dedicated.map(|tensor| {
            godray_model::vulkan::tensor::MemoryDedicatedAllocateInfoTensorArm {
                s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO_TENSOR_ARM,
                p_next: std::ptr::null(),
                tensor,
            }
        });
        let mut export = vk::ExportMemoryAllocateInfo::default();
        let mut import_win32 = vk::ImportMemoryWin32HandleInfoKHR::default();
        let mut import_fd = vk::ImportMemoryFdInfoKHR::default();
        let mut import_host = vk::ImportMemoryHostPointerInfoEXT::default();
        let mut chain: *const std::ffi::c_void = std::ptr::null();
        match external {
            Some(crate::external::Allocation::Export { handle_types }) => {
                export =
                    export.handle_types(vk::ExternalMemoryHandleTypeFlags::from_raw(handle_types));
                export.p_next = chain;
                chain = (&export as *const vk::ExportMemoryAllocateInfo<'_>).cast();
            }
            Some(crate::external::Allocation::Import {
                kind,
                handle_type,
                handle,
            }) => match kind {
                godray_model::vulkan::ExternalHandleKind::Win32 => {
                    import_win32 = import_win32
                        .handle_type(vk::ExternalMemoryHandleTypeFlags::from_raw(handle_type))
                        .handle(handle as usize as isize);
                    import_win32.p_next = chain;
                    chain = (&import_win32 as *const vk::ImportMemoryWin32HandleInfoKHR<'_>).cast();
                }
                godray_model::vulkan::ExternalHandleKind::Fd => {
                    import_fd = import_fd
                        .handle_type(vk::ExternalMemoryHandleTypeFlags::from_raw(handle_type))
                        .fd(handle as std::ffi::c_int);
                    import_fd.p_next = chain;
                    chain = (&import_fd as *const vk::ImportMemoryFdInfoKHR<'_>).cast();
                }
                godray_model::vulkan::ExternalHandleKind::HostPointer => {
                    return Err(Error::UnsupportedCapture(
                        "a host pointer memory can only be imported through its host allocation"
                            .to_owned(),
                    ));
                }
                godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer => {
                    return Err(Error::UnsupportedCapture(
                        "an Android hardware buffer memory cannot be imported through a Vulkan external memory handle"
                            .to_owned(),
                    ));
                }
            },
            Some(crate::external::Allocation::Host {
                handle_type,
                pointer,
            }) => {
                import_host = import_host
                    .handle_type(vk::ExternalMemoryHandleTypeFlags::from_raw(handle_type))
                    .host_pointer(pointer as *mut std::ffi::c_void);
                import_host.p_next = chain;
                chain = (&import_host as *const vk::ImportMemoryHostPointerInfoEXT<'_>).cast();
            }
            None => {}
        }
        if let Some(dedicated) = dedicated.as_mut() {
            dedicated.p_next = chain;
            chain = (dedicated as *const vk::MemoryDedicatedAllocateInfo<'_>).cast();
        }
        if let Some(tensor) = tensor_dedicated.as_mut() {
            tensor.p_next = chain;
            chain = (tensor
                as *const godray_model::vulkan::tensor::MemoryDedicatedAllocateInfoTensorArm)
                .cast();
        }
        let mut alignment =
            address_alignment.map(|alignment| BufferDeviceAddressAlignmentAllocateInfoValve {
                s_type: BUFFER_DEVICE_ADDRESS_ALIGNMENT_ALLOCATE_INFO_VALVE,
                p_next: std::ptr::null(),
                alignment,
            });
        if let Some(raw) = alignment.as_mut() {
            raw.p_next = chain;
            chain = (raw as *const BufferDeviceAddressAlignmentAllocateInfoValve).cast();
        }
        if effective_flags != 0 || device_mask != 0 {
            flags.p_next = chain;
            chain = (&flags as *const vk::MemoryAllocateFlagsInfo<'_>).cast();
        }
        let mut allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(size.max(1))
            .memory_type_index(memory_type);
        allocate.p_next = chain;
        check("vkAllocateMemory", unsafe {
            self.device.allocate_memory(&allocate, None)
        })
    }

    pub fn has_extension(&self, name: &str) -> bool {
        self.extensions.iter().any(|extension| extension == name)
    }

    pub fn feature_enabled(&self, structure_type: u32, field: usize) -> bool {
        self.feature_blocks.iter().any(|block| {
            block.structure_type == structure_type
                && block.values.get(field).copied().unwrap_or(0) != 0
        })
    }

    pub fn performance_query_supported(&self) -> bool {
        self.performance_query_available
            .load(std::sync::atomic::Ordering::Relaxed)
            && self.optional.acquire_profiling_lock.is_some()
            && self.optional.release_profiling_lock.is_some()
    }

    pub fn block_performance_query(&self) {
        self.performance_query_available
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn acquire_profiling_lock(&self) -> Result<Option<ProfilingLock>, Error> {
        let acquire = self
            .optional
            .acquire_profiling_lock
            .ok_or(Error::MissingExtension("VK_KHR_performance_query"))?;
        let release = self
            .optional
            .release_profiling_lock
            .ok_or(Error::MissingExtension("VK_KHR_performance_query"))?;
        let info = vk::AcquireProfilingLockInfoKHR::default()
            .flags(vk::AcquireProfilingLockFlagsKHR::empty())
            .timeout(1_000_000_000);
        let source = unsafe { acquire(self.device.handle(), &info) };
        if source != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkAcquireProfilingLockKHR",
                source,
            });
        }
        Ok(Some(ProfilingLock {
            release,
            device: self.device.handle(),
        }))
    }

    pub fn wait_idle(&self) -> Result<(), Error> {
        check("vkDeviceWaitIdle", unsafe {
            self.device.device_wait_idle()
        })
    }
}

pub struct ProfilingLock {
    release: crate::context::FnReleaseProfilingLock,
    device: vk::Device,
}

impl Drop for ProfilingLock {
    fn drop(&mut self) {
        unsafe { (self.release)(self.device) };
    }
}

impl Drop for Realm {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.device
                .destroy_pipeline_cache(self.pipeline_cache, None);
            for pool in std::mem::take(&mut self.pools).into_values() {
                self.device.destroy_command_pool(pool, None);
            }
            self.device.destroy_device(None);
        }
    }
}

fn command_pointer(
    instance: &ash::Instance,
    device: vk::Device,
    name: &std::ffi::CStr,
) -> vk::PFN_vkVoidFunction {
    unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
}

fn query_host_pointer_alignment(
    entry: &ash::Entry,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<u64, Error> {
    let pointer = unsafe {
        entry.get_instance_proc_addr(instance.handle(), c"vkGetPhysicalDeviceProperties2".as_ptr())
    }
    .or_else(|| unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkGetPhysicalDeviceProperties2KHR".as_ptr(),
        )
    })
    .ok_or(Error::MissingExtension(
        "VK_KHR_get_physical_device_properties2, which replay needs to query the captured VK_EXT_external_memory_host pointer alignment",
    ))?;
    let query: vk::PFN_vkGetPhysicalDeviceProperties2 = unsafe { std::mem::transmute(pointer) };
    let mut host = vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut host);
    unsafe { query(physical, &mut properties) };
    Ok(host.min_imported_host_pointer_alignment.max(1))
}

fn query_ray_tracing_base_alignment(
    entry: &ash::Entry,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    khr: bool,
) -> Result<u64, Error> {
    let pointer = unsafe {
        entry.get_instance_proc_addr(instance.handle(), c"vkGetPhysicalDeviceProperties2".as_ptr())
    }
    .or_else(|| unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkGetPhysicalDeviceProperties2KHR".as_ptr(),
        )
    })
    .ok_or(Error::MissingExtension(
        "VK_KHR_get_physical_device_properties2, which replay needs to query ray tracing shader group alignment",
    ))?;
    let query: vk::PFN_vkGetPhysicalDeviceProperties2 = unsafe { std::mem::transmute(pointer) };
    if khr {
        let mut ray = vk::PhysicalDeviceRayTracingPipelinePropertiesKHR::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut ray);
        unsafe { query(physical, &mut properties) };
        Ok(u64::from(ray.shader_group_base_alignment).max(1))
    } else {
        let mut ray = vk::PhysicalDeviceRayTracingPropertiesNV::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut ray);
        unsafe { query(physical, &mut properties) };
        Ok(u64::from(ray.shader_group_base_alignment).max(1))
    }
}

fn query_external_compute_queue_data_size(
    entry: &ash::Entry,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<u32, Error> {
    let pointer = unsafe {
        entry.get_instance_proc_addr(instance.handle(), c"vkGetPhysicalDeviceProperties2".as_ptr())
    }
    .or_else(|| unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkGetPhysicalDeviceProperties2KHR".as_ptr(),
        )
    })
    .ok_or(Error::MissingExtension(
        "VK_KHR_get_physical_device_properties2, which replay needs to query the external compute queue data size",
    ))?;
    let query: vk::PFN_vkGetPhysicalDeviceProperties2 = unsafe { std::mem::transmute(pointer) };
    let mut external =
        godray_model::vulkan::external_compute::PhysicalDeviceExternalComputeQueuePropertiesNv {
            s_type: godray_model::vulkan::external_compute::STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV,
            p_next: std::ptr::null_mut(),
            external_data_size: 0,
            max_external_queues: 0,
        };
    let mut properties = vk::PhysicalDeviceProperties2 {
        p_next: std::ptr::from_mut(&mut external).cast(),
        ..Default::default()
    };
    unsafe { query(physical, &mut properties) };
    Ok(external.external_data_size)
}

fn query_custom_border_color_limit(
    entry: &ash::Entry,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<u32, Error> {
    let pointer = unsafe {
        entry.get_instance_proc_addr(instance.handle(), c"vkGetPhysicalDeviceProperties2".as_ptr())
    }
    .or_else(|| unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkGetPhysicalDeviceProperties2KHR".as_ptr(),
        )
    })
    .ok_or(Error::MissingExtension(
        "VK_KHR_get_physical_device_properties2, which replay needs to query the captured VK_EXT_custom_border_color sampler limit",
    ))?;
    let query: vk::PFN_vkGetPhysicalDeviceProperties2 = unsafe { std::mem::transmute(pointer) };
    let mut custom = vk::PhysicalDeviceCustomBorderColorPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut custom);
    unsafe { query(physical, &mut properties) };
    Ok(custom.max_custom_border_color_samplers)
}

fn version_text(version: u32) -> String {
    format!(
        "{}.{}.{}",
        vk::api_version_major(version),
        vk::api_version_minor(version),
        vk::api_version_patch(version)
    )
}

fn trace(message: &str) {
    crate::context::trace(message);
}

fn load_optional(instance: &ash::Instance, handle: vk::Device) -> crate::context::OptionalCommands {
    let mut optional = crate::context::OptionalCommands {
        set_logic_op: command_pointer(instance, handle, c"vkCmdSetLogicOpEXT")
            .map(|pointer| unsafe { std::mem::transmute(pointer) }),
        set_color_write_enable: command_pointer(instance, handle, c"vkCmdSetColorWriteEnableEXT")
            .map(|pointer| unsafe { std::mem::transmute(pointer) }),
        bind_index_buffer2: command_pointer(instance, handle, c"vkCmdBindIndexBuffer2")
            .or_else(|| command_pointer(instance, handle, c"vkCmdBindIndexBuffer2KHR"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) }),
        bind_buffer_memory2: command_pointer(instance, handle, c"vkBindBufferMemory2")
            .or_else(|| command_pointer(instance, handle, c"vkBindBufferMemory2KHR"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) }),
        bind_image_memory2: command_pointer(instance, handle, c"vkBindImageMemory2")
            .or_else(|| command_pointer(instance, handle, c"vkBindImageMemory2KHR"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) }),
        set_depth_bias2: None,
        set_alpha_to_coverage_enable: None,
        set_alpha_to_one_enable: None,
        set_line_stipple_enable: None,
        set_color_blend_enable: None,
        set_color_blend_equation: None,
        set_logic_op_enable: None,
        set_rasterizer_discard_enable: command_pointer(
            instance,
            handle,
            c"vkCmdSetRasterizerDiscardEnable",
        )
        .or_else(|| command_pointer(instance, handle, c"vkCmdSetRasterizerDiscardEnableEXT"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) }),
        set_primitive_restart_index: None,
        set_patch_control_points: None,
        set_tessellation_domain_origin: None,
        set_depth_clip_enable: None,
        set_depth_clip_negative_one_to_one: None,
        set_line_stipple: None,
        push_descriptor_set: command_pointer(instance, handle, c"vkCmdPushDescriptorSetKHR")
            .or_else(|| command_pointer(instance, handle, c"vkCmdPushDescriptorSet"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) }),
        begin_query_indexed: None,
        end_query_indexed: None,
        set_viewport_with_count: None,
        set_scissor_with_count: None,
        begin_conditional_rendering: None,
        end_conditional_rendering: None,
        draw_multi: None,
        draw_multi_indexed: None,
        write_buffer_marker: None,
        write_buffer_marker2: None,
        set_polygon_mode: None,
        set_rasterization_samples: None,
        set_sample_mask: None,
        set_color_write_mask: None,
        set_vertex_input: None,
        set_provoking_vertex_mode: None,
        set_line_rasterization_mode: None,
        set_sample_locations: None,
        cmd_next_subpass2: None,
        cmd_end_render_pass2: None,
        cmd_end_rendering2: None,
        set_rendering_attachment_locations: None,
        set_rendering_input_attachment_indices: None,
        set_depth_clamp_enable: None,
        set_rasterization_stream: None,
        set_conservative_rasterization_mode: None,
        set_extra_primitive_overestimation_size: None,
        set_sample_locations_enable: None,
        set_color_blend_advanced: None,
        set_fragment_shading_rate: None,
        set_discard_rectangle: None,
        set_discard_rectangle_enable: None,
        set_discard_rectangle_mode: None,
        set_exclusive_scissor: None,
        set_exclusive_scissor_enable: None,
        set_viewport_w_scaling: None,
        set_viewport_w_scaling_enable: None,
        set_coarse_sample_order: None,
        set_coverage_modulation_table: None,
        set_coverage_modulation_mode: None,
        set_coverage_modulation_table_enable: None,
        set_coverage_reduction_mode: None,
        draw_mesh_tasks: None,
        draw_mesh_tasks_indirect: None,
        draw_mesh_tasks_indirect_count: None,
        draw_mesh_tasks_nv: None,
        create_shaders: None,
        destroy_shader: None,
        bind_shaders: None,
        set_ray_tracing_pipeline_stack_size: None,
        write_acceleration_structures_properties: None,
        cmd_trace_rays_indirect2: None,
        cmd_bind_transform_feedback_buffers: None,
        cmd_begin_transform_feedback: None,
        cmd_end_transform_feedback: None,
        cmd_draw_indirect_byte_count: None,
        cmd_copy_memory: None,
        cmd_copy_memory_to_image: None,
        cmd_copy_image_to_memory: None,
        cmd_bind_index_buffer3: None,
        cmd_bind_vertex_buffers3: None,
        cmd_bind_transform_feedback_buffers2: None,
        cmd_begin_transform_feedback2: None,
        cmd_end_transform_feedback2: None,
        cmd_draw_indirect_byte_count2: None,
        cmd_copy_query_pool_results_to_memory: None,
        cmd_dispatch_indirect2: None,
        cmd_draw_indirect2: None,
        cmd_draw_indexed_indirect2: None,
        cmd_draw_indirect_count2: None,
        cmd_draw_indexed_indirect_count2: None,
        cmd_draw_mesh_tasks_indirect2: None,
        cmd_draw_mesh_tasks_indirect_count2: None,
        cmd_fill_memory: None,
        cmd_update_memory: None,
        cmd_begin_conditional_rendering2: None,
        cmd_convert_cooperative_vector_matrix: None,
        cmd_write_marker_to_memory: None,
        cmd_resolve_image2: None,
        cmd_bind_resource_heap: None,
        cmd_bind_sampler_heap: None,
        cmd_push_data: None,
        cmd_begin_custom_resolve_ext: None,
        write_resource_descriptors: None,
        write_sampler_descriptors: None,
        register_custom_border_color: None,
        unregister_custom_border_color: None,
        bind_shading_rate_image: None,
        set_viewport_shading_rate_palette: None,
        set_shading_rate_image_enable: None,
        set_viewport_swizzle: None,
        set_coverage_to_color_enable: None,
        set_coverage_to_color_location: None,
        set_fragment_shading_rate_enum: None,
        set_representative_fragment_test_enable: None,
        set_attachment_feedback_loop_enable: None,
        set_compute_occupancy_priority: None,
        set_dispatch_parameters: None,
        set_depth_clamp_range: None,
        create_micromap: None,
        destroy_micromap: None,
        cmd_build_micromaps: None,
        cmd_copy_micromap: None,
        cmd_copy_micromap_to_memory: None,
        cmd_copy_memory_to_micromap: None,
        cmd_write_micromaps_properties: None,
        cmd_update_pipeline_indirect_buffer_nv: None,
        cmd_bind_pipeline_shader_group_nv: None,
        build_micromaps: None,
        get_micromap_build_sizes: None,
        create_acceleration_structure2: None,
        create_optical_flow_session: None,
        destroy_optical_flow_session: None,
        bind_optical_flow_session_image: None,
        cmd_optical_flow_execute: None,
        cmd_copy_memory_indirect_khr: None,
        cmd_copy_memory_indirect_nv: None,
        cmd_copy_memory_to_image_indirect_khr: None,
        cmd_copy_memory_to_image_indirect_nv: None,
        cmd_decompress_memory_ext: None,
        cmd_decompress_memory_indirect_count_ext: None,
        cmd_decompress_memory_nv: None,
        cmd_decompress_memory_indirect_count_nv: None,
        cmd_set_performance_marker_intel: None,
        cmd_set_performance_override_intel: None,
        cmd_set_performance_stream_marker_intel: None,
        cmd_set_checkpoint_nv: None,
        cmd_bind_invocation_mask_huawei: None,
        cmd_draw_cluster_huawei: None,
        cmd_draw_cluster_indirect_huawei: None,
        cmd_subpass_shading_huawei: None,
        cmd_begin_per_tile_execution_qcom: None,
        cmd_end_per_tile_execution_qcom: None,
        cmd_dispatch_tile_qcom: None,
        cmd_bind_tile_memory_qcom: None,
        cmd_build_cluster_acceleration_structure_indirect_nv: None,
        cmd_build_partitioned_acceleration_structures_nv: None,
        create_cuda_module: None,
        destroy_cuda_module: None,
        create_cuda_function: None,
        destroy_cuda_function: None,
        cmd_cuda_launch_kernel_nv: None,
        create_cu_module_nvx: None,
        destroy_cu_module_nvx: None,
        create_cu_function_nvx: None,
        destroy_cu_function_nvx: None,
        cmd_cu_launch_kernel_nvx: None,
        create_tensor_arm: None,
        destroy_tensor_arm: None,
        create_tensor_view_arm: None,
        destroy_tensor_view_arm: None,
        get_tensor_memory_requirements_arm: None,
        bind_tensor_memory_arm: None,
        cmd_copy_tensor_arm: None,
        create_data_graph_pipelines_arm: None,
        create_data_graph_pipeline_session_arm: None,
        destroy_data_graph_pipeline_session_arm: None,
        get_data_graph_pipeline_session_memory_requirements_arm: None,
        bind_data_graph_pipeline_session_memory_arm: None,
        cmd_dispatch_data_graph_arm: None,
        create_execution_graph_pipelines_amdx: None,
        get_execution_graph_pipeline_node_index_amdx: None,
        cmd_initialize_graph_scratch_memory_amdx: None,
        cmd_dispatch_graph_amdx: None,
        cmd_dispatch_graph_indirect_amdx: None,
        cmd_dispatch_graph_indirect_count_amdx: None,
        get_image_view_handle_nvx: None,
        get_image_view_handle64_nvx: None,
        get_image_view_address_nvx: None,
        get_device_combined_image_sampler_index_nvx: None,
        create_video_session_khr: None,
        destroy_video_session_khr: None,
        get_video_session_memory_requirements_khr: None,
        bind_video_session_memory_khr: None,
        create_video_session_parameters_khr: None,
        update_video_session_parameters_khr: None,
        destroy_video_session_parameters_khr: None,
        cmd_begin_video_coding_khr: None,
        cmd_control_video_coding_khr: None,
        cmd_decode_video_khr: None,
        cmd_encode_video_khr: None,
        cmd_end_video_coding_khr: None,
        create_gpa_session_amd: None,
        destroy_gpa_session_amd: None,
        set_gpa_device_clock_mode_amd: None,
        get_gpa_device_clock_info_amd: None,
        cmd_begin_gpa_session_amd: None,
        cmd_end_gpa_session_amd: None,
        cmd_begin_gpa_sample_amd: None,
        cmd_end_gpa_sample_amd: None,
        get_gpa_session_status_amd: None,
        get_gpa_session_results_amd: None,
        reset_gpa_session_amd: None,
        cmd_copy_gpa_session_results_amd: None,
        acquire_profiling_lock: None,
        release_profiling_lock: None,
        cmd_push_constants2: None,
        create_pipeline_binaries_khr: None,
        destroy_pipeline_binary_khr: None,
        create_shader_instrumentation_arm: None,
        destroy_shader_instrumentation_arm: None,
        cmd_begin_shader_instrumentation_arm: None,
        cmd_end_shader_instrumentation_arm: None,
        create_external_compute_queue_nv: None,
        destroy_external_compute_queue_nv: None,
        get_external_compute_queue_data_nv: None,
        create_deferred_operation_khr: None,
        destroy_deferred_operation_khr: None,
        get_deferred_operation_max_concurrency_khr: None,
        get_deferred_operation_result_khr: None,
        deferred_operation_join_khr: None,
    };
    macro_rules! extended {
        ($field:ident, $name:literal) => {
            optional.$field = command_pointer(instance, handle, $name)
                .map(|pointer| unsafe { std::mem::transmute(pointer) });
        };
    }
    extended!(set_depth_bias2, c"vkCmdSetDepthBias2EXT");
    extended!(
        set_alpha_to_coverage_enable,
        c"vkCmdSetAlphaToCoverageEnableEXT"
    );
    extended!(set_color_blend_enable, c"vkCmdSetColorBlendEnableEXT");
    extended!(set_color_blend_equation, c"vkCmdSetColorBlendEquationEXT");
    extended!(set_logic_op_enable, c"vkCmdSetLogicOpEnableEXT");
    extended!(
        set_primitive_restart_index,
        c"vkCmdSetPrimitiveRestartIndexEXT"
    );
    extended!(set_patch_control_points, c"vkCmdSetPatchControlPointsEXT");
    extended!(
        set_tessellation_domain_origin,
        c"vkCmdSetTessellationDomainOriginEXT"
    );
    extended!(set_depth_clip_enable, c"vkCmdSetDepthClipEnableEXT");
    extended!(
        set_depth_clip_negative_one_to_one,
        c"vkCmdSetDepthClipNegativeOneToOneEXT"
    );
    optional.set_line_stipple = command_pointer(instance, handle, c"vkCmdSetLineStippleKHR")
        .or_else(|| command_pointer(instance, handle, c"vkCmdSetLineStippleEXT"))
        .or_else(|| command_pointer(instance, handle, c"vkCmdSetLineStipple"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    extended!(begin_query_indexed, c"vkCmdBeginQueryIndexedEXT");
    extended!(end_query_indexed, c"vkCmdEndQueryIndexedEXT");
    extended!(set_alpha_to_one_enable, c"vkCmdSetAlphaToOneEnableEXT");
    extended!(set_line_stipple_enable, c"vkCmdSetLineStippleEnableEXT");
    extended!(draw_multi, c"vkCmdDrawMultiEXT");
    extended!(draw_multi_indexed, c"vkCmdDrawMultiIndexedEXT");
    extended!(write_buffer_marker, c"vkCmdWriteBufferMarkerAMD");
    extended!(write_buffer_marker2, c"vkCmdWriteBufferMarker2AMD");
    extended!(set_polygon_mode, c"vkCmdSetPolygonModeEXT");
    extended!(
        set_rasterization_samples,
        c"vkCmdSetRasterizationSamplesEXT"
    );
    extended!(set_sample_mask, c"vkCmdSetSampleMaskEXT");
    extended!(set_color_write_mask, c"vkCmdSetColorWriteMaskEXT");
    extended!(set_vertex_input, c"vkCmdSetVertexInputEXT");
    extended!(set_provoking_vertex_mode, c"vkCmdSetProvokingVertexModeEXT");
    extended!(
        set_line_rasterization_mode,
        c"vkCmdSetLineRasterizationModeEXT"
    );
    extended!(set_sample_locations, c"vkCmdSetSampleLocationsEXT");
    optional.cmd_next_subpass2 = command_pointer(instance, handle, c"vkCmdNextSubpass2")
        .or_else(|| command_pointer(instance, handle, c"vkCmdNextSubpass2KHR"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_end_render_pass2 = command_pointer(instance, handle, c"vkCmdEndRenderPass2")
        .or_else(|| command_pointer(instance, handle, c"vkCmdEndRenderPass2KHR"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_end_rendering2 = command_pointer(instance, handle, c"vkCmdEndRendering2KHR")
        .or_else(|| command_pointer(instance, handle, c"vkCmdEndRendering2EXT"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.set_rendering_attachment_locations =
        command_pointer(instance, handle, c"vkCmdSetRenderingAttachmentLocationsKHR")
            .or_else(|| command_pointer(instance, handle, c"vkCmdSetRenderingAttachmentLocations"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.set_rendering_input_attachment_indices = command_pointer(
        instance,
        handle,
        c"vkCmdSetRenderingInputAttachmentIndicesKHR",
    )
    .or_else(|| command_pointer(instance, handle, c"vkCmdSetRenderingInputAttachmentIndices"))
    .map(|pointer| unsafe { std::mem::transmute(pointer) });
    extended!(set_depth_clamp_enable, c"vkCmdSetDepthClampEnableEXT");
    extended!(set_rasterization_stream, c"vkCmdSetRasterizationStreamEXT");
    extended!(
        set_conservative_rasterization_mode,
        c"vkCmdSetConservativeRasterizationModeEXT"
    );
    extended!(
        set_extra_primitive_overestimation_size,
        c"vkCmdSetExtraPrimitiveOverestimationSizeEXT"
    );
    extended!(
        set_sample_locations_enable,
        c"vkCmdSetSampleLocationsEnableEXT"
    );
    extended!(set_color_blend_advanced, c"vkCmdSetColorBlendAdvancedEXT");
    extended!(set_fragment_shading_rate, c"vkCmdSetFragmentShadingRateKHR");
    extended!(set_discard_rectangle, c"vkCmdSetDiscardRectangleEXT");
    extended!(
        set_discard_rectangle_enable,
        c"vkCmdSetDiscardRectangleEnableEXT"
    );
    extended!(
        set_discard_rectangle_mode,
        c"vkCmdSetDiscardRectangleModeEXT"
    );
    extended!(set_exclusive_scissor, c"vkCmdSetExclusiveScissorNV");
    extended!(
        set_exclusive_scissor_enable,
        c"vkCmdSetExclusiveScissorEnableNV"
    );
    extended!(set_viewport_w_scaling, c"vkCmdSetViewportWScalingNV");
    extended!(
        set_viewport_w_scaling_enable,
        c"vkCmdSetViewportWScalingEnableNV"
    );
    extended!(set_coarse_sample_order, c"vkCmdSetCoarseSampleOrderNV");
    extended!(
        set_coverage_modulation_table,
        c"vkCmdSetCoverageModulationTableNV"
    );
    extended!(
        set_coverage_modulation_mode,
        c"vkCmdSetCoverageModulationModeNV"
    );
    extended!(
        set_coverage_modulation_table_enable,
        c"vkCmdSetCoverageModulationTableEnableNV"
    );
    extended!(
        set_coverage_reduction_mode,
        c"vkCmdSetCoverageReductionModeNV"
    );
    extended!(
        set_ray_tracing_pipeline_stack_size,
        c"vkCmdSetRayTracingPipelineStackSizeKHR"
    );
    extended!(
        write_acceleration_structures_properties,
        c"vkCmdWriteAccelerationStructuresPropertiesKHR"
    );
    extended!(cmd_trace_rays_indirect2, c"vkCmdTraceRaysIndirect2KHR");
    extended!(
        cmd_bind_transform_feedback_buffers,
        c"vkCmdBindTransformFeedbackBuffersEXT"
    );
    extended!(
        cmd_begin_transform_feedback,
        c"vkCmdBeginTransformFeedbackEXT"
    );
    extended!(cmd_end_transform_feedback, c"vkCmdEndTransformFeedbackEXT");
    extended!(
        cmd_draw_indirect_byte_count,
        c"vkCmdDrawIndirectByteCountEXT"
    );
    extended!(cmd_copy_memory, c"vkCmdCopyMemoryKHR");
    extended!(cmd_copy_memory_to_image, c"vkCmdCopyMemoryToImageKHR");
    extended!(cmd_copy_image_to_memory, c"vkCmdCopyImageToMemoryKHR");
    extended!(cmd_bind_index_buffer3, c"vkCmdBindIndexBuffer3KHR");
    extended!(cmd_bind_vertex_buffers3, c"vkCmdBindVertexBuffers3KHR");
    extended!(
        cmd_bind_transform_feedback_buffers2,
        c"vkCmdBindTransformFeedbackBuffers2EXT"
    );
    extended!(
        cmd_begin_transform_feedback2,
        c"vkCmdBeginTransformFeedback2EXT"
    );
    extended!(
        cmd_end_transform_feedback2,
        c"vkCmdEndTransformFeedback2EXT"
    );
    extended!(
        cmd_draw_indirect_byte_count2,
        c"vkCmdDrawIndirectByteCount2EXT"
    );
    extended!(
        cmd_copy_query_pool_results_to_memory,
        c"vkCmdCopyQueryPoolResultsToMemoryKHR"
    );
    extended!(cmd_dispatch_indirect2, c"vkCmdDispatchIndirect2KHR");
    extended!(cmd_draw_indirect2, c"vkCmdDrawIndirect2KHR");
    extended!(cmd_draw_indexed_indirect2, c"vkCmdDrawIndexedIndirect2KHR");
    extended!(cmd_draw_indirect_count2, c"vkCmdDrawIndirectCount2KHR");
    extended!(
        cmd_draw_indexed_indirect_count2,
        c"vkCmdDrawIndexedIndirectCount2KHR"
    );
    extended!(
        cmd_draw_mesh_tasks_indirect2,
        c"vkCmdDrawMeshTasksIndirect2EXT"
    );
    extended!(
        cmd_draw_mesh_tasks_indirect_count2,
        c"vkCmdDrawMeshTasksIndirectCount2EXT"
    );
    extended!(cmd_fill_memory, c"vkCmdFillMemoryKHR");
    extended!(cmd_update_memory, c"vkCmdUpdateMemoryKHR");
    extended!(
        cmd_begin_conditional_rendering2,
        c"vkCmdBeginConditionalRendering2EXT"
    );
    optional.cmd_convert_cooperative_vector_matrix =
        command_pointer(instance, handle, c"vkCmdConvertCooperativeVectorMatrixEXT")
            .or_else(|| command_pointer(instance, handle, c"vkCmdConvertCooperativeVectorMatrixNV"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    extended!(cmd_write_marker_to_memory, c"vkCmdWriteMarkerToMemoryAMD");
    extended!(cmd_resolve_image2, c"vkCmdResolveImage2");
    extended!(cmd_bind_resource_heap, c"vkCmdBindResourceHeapEXT");
    extended!(cmd_bind_sampler_heap, c"vkCmdBindSamplerHeapEXT");
    extended!(cmd_push_data, c"vkCmdPushDataEXT");
    optional.cmd_push_constants2 = command_pointer(instance, handle, c"vkCmdPushConstants2KHR")
        .or_else(|| command_pointer(instance, handle, c"vkCmdPushConstants2"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    extended!(create_pipeline_binaries_khr, c"vkCreatePipelineBinariesKHR");
    extended!(destroy_pipeline_binary_khr, c"vkDestroyPipelineBinaryKHR");
    extended!(
        create_shader_instrumentation_arm,
        c"vkCreateShaderInstrumentationARM"
    );
    extended!(
        destroy_shader_instrumentation_arm,
        c"vkDestroyShaderInstrumentationARM"
    );
    extended!(
        cmd_begin_shader_instrumentation_arm,
        c"vkCmdBeginShaderInstrumentationARM"
    );
    extended!(
        cmd_end_shader_instrumentation_arm,
        c"vkCmdEndShaderInstrumentationARM"
    );
    extended!(
        create_external_compute_queue_nv,
        c"vkCreateExternalComputeQueueNV"
    );
    extended!(
        destroy_external_compute_queue_nv,
        c"vkDestroyExternalComputeQueueNV"
    );
    extended!(
        get_external_compute_queue_data_nv,
        c"vkGetExternalComputeQueueDataNV"
    );
    extended!(
        create_deferred_operation_khr,
        c"vkCreateDeferredOperationKHR"
    );
    extended!(
        destroy_deferred_operation_khr,
        c"vkDestroyDeferredOperationKHR"
    );
    extended!(
        get_deferred_operation_max_concurrency_khr,
        c"vkGetDeferredOperationMaxConcurrencyKHR"
    );
    extended!(
        get_deferred_operation_result_khr,
        c"vkGetDeferredOperationResultKHR"
    );
    extended!(deferred_operation_join_khr, c"vkDeferredOperationJoinKHR");
    extended!(cmd_begin_custom_resolve_ext, c"vkCmdBeginCustomResolveEXT");
    extended!(write_resource_descriptors, c"vkWriteResourceDescriptorsEXT");
    extended!(write_sampler_descriptors, c"vkWriteSamplerDescriptorsEXT");
    extended!(
        register_custom_border_color,
        c"vkRegisterCustomBorderColorEXT"
    );
    extended!(
        unregister_custom_border_color,
        c"vkUnregisterCustomBorderColorEXT"
    );
    extended!(bind_shading_rate_image, c"vkCmdBindShadingRateImageNV");
    extended!(
        set_viewport_shading_rate_palette,
        c"vkCmdSetViewportShadingRatePaletteNV"
    );
    extended!(
        set_shading_rate_image_enable,
        c"vkCmdSetShadingRateImageEnableNV"
    );
    extended!(set_viewport_swizzle, c"vkCmdSetViewportSwizzleNV");
    extended!(
        set_coverage_to_color_enable,
        c"vkCmdSetCoverageToColorEnableNV"
    );
    extended!(
        set_coverage_to_color_location,
        c"vkCmdSetCoverageToColorLocationNV"
    );
    extended!(
        set_fragment_shading_rate_enum,
        c"vkCmdSetFragmentShadingRateEnumNV"
    );
    extended!(
        set_representative_fragment_test_enable,
        c"vkCmdSetRepresentativeFragmentTestEnableNV"
    );
    extended!(
        set_attachment_feedback_loop_enable,
        c"vkCmdSetAttachmentFeedbackLoopEnableEXT"
    );
    extended!(
        set_compute_occupancy_priority,
        c"vkCmdSetComputeOccupancyPriorityNV"
    );
    extended!(set_dispatch_parameters, c"vkCmdSetDispatchParametersARM");
    extended!(set_depth_clamp_range, c"vkCmdSetDepthClampRangeEXT");
    optional.set_viewport_with_count =
        command_pointer(instance, handle, c"vkCmdSetViewportWithCount")
            .or_else(|| command_pointer(instance, handle, c"vkCmdSetViewportWithCountEXT"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.set_scissor_with_count =
        command_pointer(instance, handle, c"vkCmdSetScissorWithCount")
            .or_else(|| command_pointer(instance, handle, c"vkCmdSetScissorWithCountEXT"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.begin_conditional_rendering =
        command_pointer(instance, handle, c"vkCmdBeginConditionalRenderingEXT")
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.end_conditional_rendering =
        command_pointer(instance, handle, c"vkCmdEndConditionalRenderingEXT")
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    extended!(draw_mesh_tasks, c"vkCmdDrawMeshTasksEXT");
    extended!(draw_mesh_tasks_indirect, c"vkCmdDrawMeshTasksIndirectEXT");
    extended!(
        draw_mesh_tasks_indirect_count,
        c"vkCmdDrawMeshTasksIndirectCountEXT"
    );
    extended!(draw_mesh_tasks_nv, c"vkCmdDrawMeshTasksNV");
    optional.create_shaders = command_pointer(instance, handle, c"vkCreateShadersEXT")
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.destroy_shader = command_pointer(instance, handle, c"vkDestroyShaderEXT")
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.bind_shaders = command_pointer(instance, handle, c"vkCmdBindShadersEXT")
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.create_micromap = command_pointer(instance, handle, c"vkCreateMicromapEXT")
        .or_else(|| command_pointer(instance, handle, c"vkCreateMicromapKHR"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.destroy_micromap = command_pointer(instance, handle, c"vkDestroyMicromapEXT")
        .or_else(|| command_pointer(instance, handle, c"vkDestroyMicromapKHR"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_build_micromaps = command_pointer(instance, handle, c"vkCmdBuildMicromapsEXT")
        .or_else(|| command_pointer(instance, handle, c"vkCmdBuildMicromapsKHR"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_copy_micromap = command_pointer(instance, handle, c"vkCmdCopyMicromapEXT")
        .or_else(|| command_pointer(instance, handle, c"vkCmdCopyMicromapKHR"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_copy_micromap_to_memory =
        command_pointer(instance, handle, c"vkCmdCopyMicromapToMemoryEXT")
            .or_else(|| command_pointer(instance, handle, c"vkCmdCopyMicromapToMemoryKHR"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_copy_memory_to_micromap =
        command_pointer(instance, handle, c"vkCmdCopyMemoryToMicromapEXT")
            .or_else(|| command_pointer(instance, handle, c"vkCmdCopyMemoryToMicromapKHR"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_write_micromaps_properties =
        command_pointer(instance, handle, c"vkCmdWriteMicromapsPropertiesEXT")
            .or_else(|| command_pointer(instance, handle, c"vkCmdWriteMicromapsPropertiesKHR"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_update_pipeline_indirect_buffer_nv =
        command_pointer(instance, handle, c"vkCmdUpdatePipelineIndirectBufferNV")
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.cmd_bind_pipeline_shader_group_nv =
        command_pointer(instance, handle, c"vkCmdBindPipelineShaderGroupNV")
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.build_micromaps = command_pointer(instance, handle, c"vkBuildMicromapsEXT")
        .or_else(|| command_pointer(instance, handle, c"vkBuildMicromapsKHR"))
        .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.get_micromap_build_sizes =
        command_pointer(instance, handle, c"vkGetMicromapBuildSizesEXT")
            .or_else(|| command_pointer(instance, handle, c"vkGetMicromapBuildSizesKHR"))
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    optional.create_acceleration_structure2 =
        command_pointer(instance, handle, c"vkCreateAccelerationStructure2KHR")
            .map(|pointer| unsafe { std::mem::transmute(pointer) });
    extended!(create_optical_flow_session, c"vkCreateOpticalFlowSessionNV");
    extended!(
        destroy_optical_flow_session,
        c"vkDestroyOpticalFlowSessionNV"
    );
    extended!(
        bind_optical_flow_session_image,
        c"vkBindOpticalFlowSessionImageNV"
    );
    extended!(cmd_optical_flow_execute, c"vkCmdOpticalFlowExecuteNV");
    extended!(cmd_copy_memory_indirect_khr, c"vkCmdCopyMemoryIndirectKHR");
    extended!(cmd_copy_memory_indirect_nv, c"vkCmdCopyMemoryIndirectNV");
    extended!(
        cmd_copy_memory_to_image_indirect_khr,
        c"vkCmdCopyMemoryToImageIndirectKHR"
    );
    extended!(
        cmd_copy_memory_to_image_indirect_nv,
        c"vkCmdCopyMemoryToImageIndirectNV"
    );
    extended!(cmd_decompress_memory_ext, c"vkCmdDecompressMemoryEXT");
    extended!(
        cmd_decompress_memory_indirect_count_ext,
        c"vkCmdDecompressMemoryIndirectCountEXT"
    );
    extended!(cmd_decompress_memory_nv, c"vkCmdDecompressMemoryNV");
    extended!(
        cmd_decompress_memory_indirect_count_nv,
        c"vkCmdDecompressMemoryIndirectCountNV"
    );
    extended!(
        cmd_set_performance_marker_intel,
        c"vkCmdSetPerformanceMarkerINTEL"
    );
    extended!(
        cmd_set_performance_override_intel,
        c"vkCmdSetPerformanceOverrideINTEL"
    );
    extended!(
        cmd_set_performance_stream_marker_intel,
        c"vkCmdSetPerformanceStreamMarkerINTEL"
    );
    extended!(cmd_set_checkpoint_nv, c"vkCmdSetCheckpointNV");
    extended!(
        cmd_bind_invocation_mask_huawei,
        c"vkCmdBindInvocationMaskHUAWEI"
    );
    extended!(cmd_draw_cluster_huawei, c"vkCmdDrawClusterHUAWEI");
    extended!(
        cmd_draw_cluster_indirect_huawei,
        c"vkCmdDrawClusterIndirectHUAWEI"
    );
    extended!(cmd_subpass_shading_huawei, c"vkCmdSubpassShadingHUAWEI");
    extended!(
        cmd_begin_per_tile_execution_qcom,
        c"vkCmdBeginPerTileExecutionQCOM"
    );
    extended!(
        cmd_end_per_tile_execution_qcom,
        c"vkCmdEndPerTileExecutionQCOM"
    );
    extended!(cmd_dispatch_tile_qcom, c"vkCmdDispatchTileQCOM");
    extended!(cmd_bind_tile_memory_qcom, c"vkCmdBindTileMemoryQCOM");
    extended!(
        cmd_build_cluster_acceleration_structure_indirect_nv,
        c"vkCmdBuildClusterAccelerationStructureIndirectNV"
    );
    extended!(
        cmd_build_partitioned_acceleration_structures_nv,
        c"vkCmdBuildPartitionedAccelerationStructuresNV"
    );
    extended!(create_cuda_module, c"vkCreateCudaModuleNV");
    extended!(destroy_cuda_module, c"vkDestroyCudaModuleNV");
    extended!(create_cuda_function, c"vkCreateCudaFunctionNV");
    extended!(destroy_cuda_function, c"vkDestroyCudaFunctionNV");
    extended!(cmd_cuda_launch_kernel_nv, c"vkCmdCudaLaunchKernelNV");
    extended!(create_cu_module_nvx, c"vkCreateCuModuleNVX");
    extended!(destroy_cu_module_nvx, c"vkDestroyCuModuleNVX");
    extended!(create_cu_function_nvx, c"vkCreateCuFunctionNVX");
    extended!(destroy_cu_function_nvx, c"vkDestroyCuFunctionNVX");
    extended!(cmd_cu_launch_kernel_nvx, c"vkCmdCuLaunchKernelNVX");
    extended!(create_tensor_arm, c"vkCreateTensorARM");
    extended!(destroy_tensor_arm, c"vkDestroyTensorARM");
    extended!(create_tensor_view_arm, c"vkCreateTensorViewARM");
    extended!(destroy_tensor_view_arm, c"vkDestroyTensorViewARM");
    extended!(
        get_tensor_memory_requirements_arm,
        c"vkGetTensorMemoryRequirementsARM"
    );
    extended!(bind_tensor_memory_arm, c"vkBindTensorMemoryARM");
    extended!(cmd_copy_tensor_arm, c"vkCmdCopyTensorARM");
    extended!(
        create_data_graph_pipelines_arm,
        c"vkCreateDataGraphPipelinesARM"
    );
    extended!(
        create_data_graph_pipeline_session_arm,
        c"vkCreateDataGraphPipelineSessionARM"
    );
    extended!(
        destroy_data_graph_pipeline_session_arm,
        c"vkDestroyDataGraphPipelineSessionARM"
    );
    extended!(
        get_data_graph_pipeline_session_memory_requirements_arm,
        c"vkGetDataGraphPipelineSessionMemoryRequirementsARM"
    );
    extended!(
        bind_data_graph_pipeline_session_memory_arm,
        c"vkBindDataGraphPipelineSessionMemoryARM"
    );
    extended!(get_image_view_handle_nvx, c"vkGetImageViewHandleNVX");
    extended!(get_image_view_handle64_nvx, c"vkGetImageViewHandle64NVX");
    extended!(get_image_view_address_nvx, c"vkGetImageViewAddressNVX");
    extended!(
        get_device_combined_image_sampler_index_nvx,
        c"vkGetDeviceCombinedImageSamplerIndexNVX"
    );
    extended!(create_video_session_khr, c"vkCreateVideoSessionKHR");
    extended!(destroy_video_session_khr, c"vkDestroyVideoSessionKHR");
    extended!(
        get_video_session_memory_requirements_khr,
        c"vkGetVideoSessionMemoryRequirementsKHR"
    );
    extended!(
        bind_video_session_memory_khr,
        c"vkBindVideoSessionMemoryKHR"
    );
    extended!(
        create_video_session_parameters_khr,
        c"vkCreateVideoSessionParametersKHR"
    );
    extended!(
        update_video_session_parameters_khr,
        c"vkUpdateVideoSessionParametersKHR"
    );
    extended!(
        destroy_video_session_parameters_khr,
        c"vkDestroyVideoSessionParametersKHR"
    );
    extended!(cmd_begin_video_coding_khr, c"vkCmdBeginVideoCodingKHR");
    extended!(cmd_control_video_coding_khr, c"vkCmdControlVideoCodingKHR");
    extended!(cmd_decode_video_khr, c"vkCmdDecodeVideoKHR");
    extended!(cmd_encode_video_khr, c"vkCmdEncodeVideoKHR");
    extended!(cmd_end_video_coding_khr, c"vkCmdEndVideoCodingKHR");
    extended!(cmd_dispatch_data_graph_arm, c"vkCmdDispatchDataGraphARM");
    extended!(
        create_execution_graph_pipelines_amdx,
        c"vkCreateExecutionGraphPipelinesAMDX"
    );
    extended!(
        get_execution_graph_pipeline_node_index_amdx,
        c"vkGetExecutionGraphPipelineNodeIndexAMDX"
    );
    extended!(
        cmd_initialize_graph_scratch_memory_amdx,
        c"vkCmdInitializeGraphScratchMemoryAMDX"
    );
    extended!(cmd_dispatch_graph_amdx, c"vkCmdDispatchGraphAMDX");
    extended!(
        cmd_dispatch_graph_indirect_amdx,
        c"vkCmdDispatchGraphIndirectAMDX"
    );
    extended!(
        cmd_dispatch_graph_indirect_count_amdx,
        c"vkCmdDispatchGraphIndirectCountAMDX"
    );
    extended!(create_gpa_session_amd, c"vkCreateGpaSessionAMD");
    extended!(destroy_gpa_session_amd, c"vkDestroyGpaSessionAMD");
    extended!(set_gpa_device_clock_mode_amd, c"vkSetGpaDeviceClockModeAMD");
    extended!(get_gpa_device_clock_info_amd, c"vkGetGpaDeviceClockInfoAMD");
    extended!(cmd_begin_gpa_session_amd, c"vkCmdBeginGpaSessionAMD");
    extended!(cmd_end_gpa_session_amd, c"vkCmdEndGpaSessionAMD");
    extended!(cmd_begin_gpa_sample_amd, c"vkCmdBeginGpaSampleAMD");
    extended!(cmd_end_gpa_sample_amd, c"vkCmdEndGpaSampleAMD");
    extended!(get_gpa_session_status_amd, c"vkGetGpaSessionStatusAMD");
    extended!(get_gpa_session_results_amd, c"vkGetGpaSessionResultsAMD");
    extended!(reset_gpa_session_amd, c"vkResetGpaSessionAMD");
    extended!(
        cmd_copy_gpa_session_results_amd,
        c"vkCmdCopyGpaSessionResultsAMD"
    );
    extended!(acquire_profiling_lock, c"vkAcquireProfilingLockKHR");
    extended!(release_profiling_lock, c"vkReleaseProfilingLockKHR");
    optional
}
