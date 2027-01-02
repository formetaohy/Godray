use std::collections::BTreeSet;
use std::ffi::CStr;
use std::sync::Arc;

use crate::frame::{Capture, Frame, HOST_QUEUE};
use ash::vk;
use godray_core::ObjectId;
use godray_model::capability::CapabilityDiagnostic;

use crate::device::{DevicePlan, Requirements};
use crate::error::Error;
use crate::realm::Realm;

pub struct Federation {
    entry: ash::Entry,
    instance: ash::Instance,
    pub realms: Vec<Arc<Realm>>,
    active: Vec<usize>,
    pub validation: Option<Validation>,
    pub capabilities: Vec<CapabilityDiagnostic>,
    pub warnings: Vec<String>,
    api_version: u32,
}

pub struct Validation {
    loader: ash::ext::debug_utils::Instance,
    messenger: vk::DebugUtilsMessengerEXT,
    messages: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Validation {
    pub fn messages(&self) -> Vec<String> {
        match self.messages.lock() {
            Ok(messages) => messages.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    pub fn clear(&self) {
        match self.messages.lock() {
            Ok(mut messages) => messages.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
    }
}

unsafe extern "system" fn validation_message(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    kinds: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    user: *mut std::ffi::c_void,
) -> vk::Bool32 {
    if data.is_null() || user.is_null() {
        return vk::FALSE;
    }
    let data = unsafe { &*data };
    let messages = unsafe { &*user.cast::<std::sync::Mutex<Vec<String>>>() };
    let text = if data.p_message.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(data.p_message) }
            .to_string_lossy()
            .into_owned()
    };
    let duplicate_notice =
        text.contains("has now been reported") && text.contains("duplicate_message_limit");
    let severity = if duplicate_notice {
        "warning"
    } else if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        "error"
    } else if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::WARNING) {
        "warning"
    } else {
        "info"
    };
    let mut labels = Vec::new();
    for (flag, label) in [
        (vk::DebugUtilsMessageTypeFlagsEXT::GENERAL, "general"),
        (vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION, "validation"),
        (
            vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
            "performance",
        ),
        (
            vk::DebugUtilsMessageTypeFlagsEXT::DEVICE_ADDRESS_BINDING,
            "device_address_binding",
        ),
    ] {
        if kinds.contains(flag) {
            labels.push(label);
        }
    }
    let entry = format!(
        "{severity}[{}] {text}",
        if labels.is_empty() {
            "-".to_owned()
        } else {
            labels.join("|")
        }
    );
    if let Ok(mut messages) = messages.lock()
        && !messages.contains(&entry)
    {
        messages.push(entry);
    }
    vk::FALSE
}

fn instance_creation_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Federation {
    pub fn create(capture: &Capture, validate: bool) -> Result<Self, Error> {
        Self::create_with(capture, validate, Requirements::default())
    }

    pub fn create_with(
        capture: &Capture,
        validate: bool,
        requirements: Requirements,
    ) -> Result<Self, Error> {
        let all = (0..capture.devices.len()).collect();
        Self::create_with_active(capture, validate, requirements, &all)
    }

    pub fn create_with_active(
        capture: &Capture,
        validate: bool,
        requirements: Requirements,
        active: &BTreeSet<usize>,
    ) -> Result<Self, Error> {
        if capture.devices.is_empty() {
            return Err(Error::NoDevice);
        }
        let plans: Vec<DevicePlan> = (0..capture.devices.len())
            .map(|index| DevicePlan::of(capture, index))
            .collect::<Result<_, Error>>()?;
        Self::create_planned(&plans, validate, requirements, active)
    }

    pub fn create_planned(
        plans: &[DevicePlan],
        validate: bool,
        requirements: Requirements,
        active: &BTreeSet<usize>,
    ) -> Result<Self, Error> {
        if plans.is_empty() {
            return Err(Error::NoDevice);
        }
        let active: Vec<usize> = (0..plans.len())
            .filter(|index| active.contains(index))
            .collect();
        if active.is_empty() {
            return Err(Error::NoDevice);
        }
        let mut warnings: Vec<String> = Vec::new();
        let shared = plans[active[0]].profile.clone();
        let _instance_guard = instance_creation_lock();
        let entry =
            unsafe { ash::Entry::load() }.map_err(|error| Error::Loader(error.to_string()))?;
        trace("entry loaded");
        let instance_extensions = unsafe { entry.enumerate_instance_extension_properties(None) }
            .map_err(|source| Error::Vulkan {
                call: "vkEnumerateInstanceExtensionProperties",
                source,
            })?;
        let available_instance_extensions: Vec<String> = instance_extensions
            .iter()
            .map(|extension| {
                unsafe { CStr::from_ptr(extension.extension_name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let mut instance_extension_names =
            shared.instance_extensions(&available_instance_extensions)?;
        let debug_utils = available_instance_extensions
            .iter()
            .any(|extension| extension == "VK_EXT_debug_utils");
        if validate && !debug_utils {
            return Err(Error::MissingDebugUtils);
        }
        if validate
            && !instance_extension_names
                .iter()
                .any(|extension| extension == "VK_EXT_debug_utils")
        {
            instance_extension_names.push("VK_EXT_debug_utils".to_owned());
        }
        let mut captured_with_driver_state: Vec<u32> = active
            .iter()
            .flat_map(|index| {
                plans[*index]
                    .driver_states
                    .iter()
                    .map(|state| state.physical_device)
            })
            .collect();
        captured_with_driver_state.sort_unstable();
        captured_with_driver_state.dedup();
        let driver_state_extension = !captured_with_driver_state.is_empty();
        if driver_state_extension {
            if available_instance_extensions
                .iter()
                .any(|extension| extension == crate::driver_state::EXTENSION)
            {
                if !instance_extension_names
                    .iter()
                    .any(|extension| extension == crate::driver_state::EXTENSION)
                {
                    instance_extension_names.push(crate::driver_state::EXTENSION.to_owned());
                }
            } else {
                warnings.push(format!(
                    "the capture holds application driver state for physical device(s) {captured_with_driver_state:?}, but this loader does not offer {}, so replay cannot restore it and driver-side compilation behavior may differ",
                    crate::driver_state::EXTENSION
                ));
            }
        }
        let instance_extension_strings: Vec<std::ffi::CString> = instance_extension_names
            .iter()
            .map(|name| crate::context::c_string(name))
            .collect::<Result<_, Error>>()?;
        let instance_extension_pointers: Vec<*const std::ffi::c_char> = instance_extension_strings
            .iter()
            .map(|name| name.as_ptr())
            .collect();
        let layer_names: Vec<*const std::ffi::c_char> = if validate {
            let available = unsafe { entry.enumerate_instance_layer_properties() }
                .map_err(|source| Error::Vulkan {
                    call: "vkEnumerateInstanceLayerProperties",
                    source,
                })?
                .iter()
                .any(|layer| {
                    unsafe { CStr::from_ptr(layer.layer_name.as_ptr()) }.to_bytes()
                        == b"VK_LAYER_KHRONOS_validation"
                });
            if !available {
                return Err(Error::MissingValidationLayer);
            }
            vec![c"VK_LAYER_KHRONOS_validation".as_ptr()]
        } else {
            Vec::new()
        };
        let supported_api = unsafe { entry.try_enumerate_instance_version() }
            .map_err(|source| Error::Vulkan {
                call: "vkEnumerateInstanceVersion",
                source,
            })?
            .unwrap_or(vk::API_VERSION_1_0);
        let application = vk::ApplicationInfo::default()
            .application_name(c"godray replay")
            .application_version(1)
            .engine_name(c"godray")
            .engine_version(1)
            .api_version(shared.instance_api_version().max(supported_api));
        let mut instance_info = vk::InstanceCreateInfo::default()
            .application_info(&application)
            .enabled_extension_names(&instance_extension_pointers)
            .enabled_layer_names(&layer_names);
        if instance_extension_names
            .iter()
            .any(|extension| extension == "VK_KHR_portability_enumeration")
        {
            instance_info = instance_info.flags(vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR);
        }
        let instance =
            unsafe { entry.create_instance(&instance_info, None) }.map_err(|source| {
                Error::Vulkan {
                    call: "vkCreateInstance",
                    source,
                }
            })?;
        trace("instance created");
        let validation = if validate {
            let loader = ash::ext::debug_utils::Instance::new(&entry, &instance);
            let messages = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
                .message_severity(
                    vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                        | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
                )
                .message_type(
                    vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                        | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                        | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
                )
                .pfn_user_callback(Some(validation_message))
                .user_data(std::sync::Arc::as_ptr(&messages).cast_mut().cast());
            let messenger =
                unsafe { loader.create_debug_utils_messenger(&info, None) }.map_err(|source| {
                    unsafe { instance.destroy_instance(None) };
                    Error::Vulkan {
                        call: "vkCreateDebugUtilsMessengerEXT",
                        source,
                    }
                })?;
            Some(Validation {
                loader,
                messenger,
                messages,
            })
        } else {
            None
        };
        let (physical_devices, choices) = crate::device::enumerate_physical_choices(&instance)?;
        let active_plans: Vec<&DevicePlan> = active.iter().map(|index| &plans[*index]).collect();
        let groups = if active_plans
            .iter()
            .any(|plan| plan.group_target_names.len() > 1)
        {
            crate::device::enumerate_physical_groups(&instance, &physical_devices)?
        } else {
            Vec::new()
        };
        let targets: Vec<crate::device::DeviceTarget> =
            active_plans.iter().map(|plan| plan.target()).collect();
        let assigned =
            crate::device::assign_device_groups(&targets, &choices, &groups, &mut warnings)?;
        if driver_state_extension
            && instance_extension_names
                .iter()
                .any(|extension| extension == crate::driver_state::EXTENSION)
        {
            let mut restore_targets: std::collections::BTreeMap<
                usize,
                Vec<(u32, &godray_model::vulkan::DriverState)>,
            > = std::collections::BTreeMap::new();
            for (plan, assignment) in active_plans.iter().zip(assigned.iter()) {
                for (position, capture_physical) in plan.capture_physicals.iter().enumerate() {
                    let Some(replay_physical) = assignment.members.get(position).copied() else {
                        continue;
                    };
                    if let Some(state) = plan
                        .driver_states
                        .iter()
                        .find(|state| state.physical_device == *capture_physical)
                    {
                        restore_targets
                            .entry(replay_physical)
                            .or_default()
                            .push((*capture_physical, state));
                    }
                }
            }
            for (physical_index, candidates) in restore_targets {
                let physical = physical_devices[physical_index];
                let Some((captured, state)) = candidates.first() else {
                    continue;
                };
                if candidates.iter().skip(1).any(|(_, other)| *other != *state) {
                    warnings.push(format!(
                        "the capture holds conflicting application driver states for physical device(s) mapped to {}, so replay restores only captured physical device {captured}",
                        choices[physical_index].name
                    ));
                }
                match crate::driver_state::restore(&entry, &instance, physical, state) {
                    Ok(crate::driver_state::Restore::Restored) => {}
                    Ok(crate::driver_state::Restore::Unsupported(reason)) => warnings.push(format!(
                        "application driver state for captured physical device {captured} cannot be restored: {reason}; replay continues without restored driver state"
                    )),
                    Ok(crate::driver_state::Restore::Incompatible { actual }) => {
                        warnings.push(format!(
                            "captured application driver state for physical device {captured} has compatibility UUID {} but {} reports {}; replay continues without restored driver state",
                            crate::driver_state::uuid_text(&state.compat_uuid),
                            choices[physical_index].name,
                            crate::driver_state::uuid_text(&actual)
                        ));
                    }
                    Err(error) => {
                        if let Some(validation) = validation.as_ref() {
                            unsafe {
                                validation
                                    .loader
                                    .destroy_debug_utils_messenger(validation.messenger, None);
                                instance.destroy_instance(None);
                            }
                        } else {
                            unsafe { instance.destroy_instance(None) };
                        }
                        return Err(error);
                    }
                }
            }
        }
        let mut created: Vec<Option<Arc<Realm>>> = vec![None; plans.len()];
        for (position, &index) in active.iter().enumerate() {
            let plan = &plans[index];
            let assignment = &assigned[position];
            let selected: Vec<vk::PhysicalDevice> = assignment
                .members
                .iter()
                .map(|position| physical_devices[*position])
                .collect();
            let result = Realm::create_planned(
                &entry,
                &instance,
                plan,
                &selected,
                assignment.primary,
                requirements,
            );
            match result {
                Ok(realm) => created[index] = Some(Arc::new(realm)),
                Err(error) => {
                    trace(&format!(
                        "realm {} creation failed: {error}",
                        plan.device_index
                    ));
                    drop(created);
                    if let Some(validation) = validation.as_ref() {
                        unsafe {
                            validation
                                .loader
                                .destroy_debug_utils_messenger(validation.messenger, None);
                            instance.destroy_instance(None);
                        }
                    } else {
                        unsafe { instance.destroy_instance(None) };
                    }
                    return Err(error);
                }
            }
        }
        let fallback = Arc::clone(
            created[active[0]]
                .as_ref()
                .expect("first active realm was created"),
        );
        let realms: Vec<Arc<Realm>> = created
            .into_iter()
            .map(|realm| realm.unwrap_or_else(|| Arc::clone(&fallback)))
            .collect();
        let mut capabilities = Vec::new();
        for &index in &active {
            let realm = &realms[index];
            warnings.extend(realm.warnings.iter().cloned());
            capabilities.extend(realm.capabilities.iter().cloned());
        }
        capabilities.sort();
        capabilities.dedup();
        Ok(Self {
            entry,
            instance,
            realms,
            active,
            validation,
            capabilities,
            warnings,
            api_version: shared.instance_api_version().max(supported_api),
        })
    }

    pub fn active_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.active.iter().copied()
    }

    pub fn active_realms(&self) -> impl Iterator<Item = (usize, &Realm)> + '_ {
        self.active
            .iter()
            .map(|&index| (index, self.realms[index].as_ref()))
    }

    pub fn is_active(&self, index: usize) -> bool {
        self.active.binary_search(&index).is_ok()
    }

    pub fn instance(&self) -> &ash::Instance {
        &self.instance
    }

    pub fn device_api(&self) -> u32 {
        self.api_version
    }

    pub fn realm(&self, index: usize) -> &Realm {
        self.realms[index].as_ref()
    }

    pub fn realm_of(&self, capture: &Capture, id: ObjectId) -> Result<usize, Error> {
        let entry = capture
            .objects
            .get(id)
            .ok_or(Error::MissingObject(id.raw()))?;
        let index = validated_owner(id, entry.device, self.realms.len())?;
        if !self.is_active(index) {
            return Err(Error::MissingRealm(index as u32));
        }
        Ok(index)
    }

    pub fn object_realm<'a>(&'a self, capture: &Capture, id: ObjectId) -> Result<&'a Realm, Error> {
        Ok(self.realm(self.realm_of(capture, id)?))
    }

    pub fn queue_device(&self, capture: &Capture, queue: u32) -> Result<usize, Error> {
        let device = capture
            .queues
            .get(&queue)
            .map(|info| info.device)
            .ok_or(Error::MissingQueue(queue))?;
        let index = device as usize;
        if index >= self.realms.len() {
            return Err(Error::QueueDeviceOutOfRange {
                queue,
                device,
                realms: self.realms.len(),
            });
        }
        if !self.is_active(index) {
            return Err(Error::MissingRealm(device));
        }
        Ok(index)
    }

    pub fn queue_realm<'a>(&'a self, capture: &Capture, queue: u32) -> Result<&'a Realm, Error> {
        Ok(self.realm(self.queue_device(capture, queue)?))
    }

    pub fn wait_idle(&self) -> Result<(), Error> {
        for (_, realm) in self.active_realms() {
            realm.wait_idle()?;
        }
        Ok(())
    }

    pub fn name(&self) -> String {
        match self.active.len() {
            1 => self.realm(self.active[0]).name.clone(),
            _ => self
                .active_realms()
                .map(|(_, realm)| realm.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

pub fn used_devices(capture: &Capture, frame: &Frame) -> BTreeSet<usize> {
    let mut used = BTreeSet::new();
    for entry in capture.objects.iter() {
        if let Some(device) = entry.device {
            used.insert(device as usize);
        }
    }
    for event in &frame.events {
        if event.queue == HOST_QUEUE {
            continue;
        }
        if let Some(info) = capture.queues.get(&event.queue) {
            used.insert(info.device as usize);
        }
    }
    for &(device, _, _) in capture.combined_image_sampler_indices.keys() {
        used.insert(device as usize);
    }
    for target in capture.internal_handles.keys() {
        if let godray_model::vulkan::InternalHandleTarget::Device(index) = target {
            used.insert(*index as usize);
        }
    }
    for event in &capture.border_color_events {
        used.insert(event.device as usize);
    }
    used.retain(|index| *index < capture.devices.len());
    if used.is_empty() && !capture.devices.is_empty() {
        used.insert(0);
    }
    used
}

impl Drop for Federation {
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.realms));
        unsafe {
            if let Some(validation) = self.validation.take() {
                validation
                    .loader
                    .destroy_debug_utils_messenger(validation.messenger, None);
            }
            self.instance.destroy_instance(None);
        }
        let _ = &self.entry;
    }
}

pub fn validated_owner(id: ObjectId, device: Option<u32>, realms: usize) -> Result<usize, Error> {
    let device = device.ok_or(Error::UnattributedObject(id))?;
    let index = device as usize;
    if index >= realms {
        return Err(Error::DeviceOutOfRange {
            object: id,
            device,
            realms,
        });
    }
    Ok(index)
}

fn trace(message: &str) {
    crate::context::trace(message);
}
