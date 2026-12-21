use std::ffi::CStr;

use ash::vk;
use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::capability::CapabilityDiagnostic;

use crate::device::{DevicePlan, Requirements};
use crate::error::Error;
use crate::realm::Realm;

pub struct Federation {
    entry: ash::Entry,
    instance: ash::Instance,
    pub realms: Vec<Realm>,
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
    let severity = if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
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
    if let Ok(mut messages) = messages.lock() {
        messages.push(entry);
    }
    vk::FALSE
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
        if capture.devices.is_empty() {
            return Err(Error::NoDevice);
        }
        let plans: Vec<DevicePlan> = (0..capture.devices.len())
            .map(|index| DevicePlan::of(capture, index))
            .collect::<Result<_, Error>>()?;
        Self::create_planned(&plans, validate, requirements)
    }

    pub fn create_planned(
        plans: &[DevicePlan],
        validate: bool,
        requirements: Requirements,
    ) -> Result<Self, Error> {
        if plans.is_empty() {
            return Err(Error::NoDevice);
        }
        let mut warnings: Vec<String> = Vec::new();
        let shared = plans[0].profile.clone();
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
        let mut captured_with_driver_state: Vec<u32> = plans
            .iter()
            .flat_map(|plan| plan.driver_states.iter().map(|state| state.physical_device))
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
            .application_name(c"lampas replay")
            .application_version(1)
            .engine_name(c"lampas")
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
        let groups = if plans.iter().any(|plan| plan.group_target_names.len() > 1) {
            crate::device::enumerate_physical_groups(&instance, &physical_devices)?
        } else {
            Vec::new()
        };
        let targets: Vec<crate::device::DeviceTarget> =
            plans.iter().map(|plan| plan.target()).collect();
        let assigned =
            crate::device::assign_device_groups(&targets, &choices, &groups, &mut warnings)?;
        if driver_state_extension
            && instance_extension_names
                .iter()
                .any(|extension| extension == crate::driver_state::EXTENSION)
        {
            let mut restore_targets: std::collections::BTreeMap<
                usize,
                Vec<(u32, &lampas_model::vulkan::DriverState)>,
            > = std::collections::BTreeMap::new();
            for (plan, assignment) in plans.iter().zip(assigned.iter()) {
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
        let mut realms = Vec::with_capacity(plans.len());
        let mut first_error: Option<Error> = None;
        let results: Vec<Result<Realm, Error>> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(plans.len());
            let entry_ref = &entry;
            let instance_ref = &instance;
            for (index, plan) in plans.iter().enumerate() {
                let assignment = &assigned[index];
                let selected: Vec<vk::PhysicalDevice> = assignment
                    .members
                    .iter()
                    .map(|position| physical_devices[*position])
                    .collect();
                let primary = assignment.primary;
                handles.push(scope.spawn(move || {
                    Realm::create_planned(
                        entry_ref,
                        instance_ref,
                        plan,
                        &selected,
                        primary,
                        requirements,
                    )
                }));
            }
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .expect("lampas realm creation thread must not panic")
                })
                .collect()
        });
        for result in results {
            match result {
                Ok(realm) => realms.push(realm),
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            drop(realms);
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
        let mut capabilities = Vec::new();
        for realm in &realms {
            warnings.extend(realm.warnings.iter().cloned());
            capabilities.extend(realm.capabilities.iter().cloned());
        }
        capabilities.sort();
        capabilities.dedup();
        Ok(Self {
            entry,
            instance,
            realms,
            validation,
            capabilities,
            warnings,
            api_version: shared.instance_api_version().max(supported_api),
        })
    }

    pub fn instance(&self) -> &ash::Instance {
        &self.instance
    }

    pub fn device_api(&self) -> u32 {
        self.api_version
    }

    pub fn realm(&self, index: usize) -> &Realm {
        &self.realms[index]
    }

    pub fn realm_of(&self, capture: &Capture, id: ObjectId) -> Result<usize, Error> {
        let entry = capture
            .objects
            .get(id)
            .ok_or(Error::MissingObject(id.raw()))?;
        validated_owner(id, entry.device, self.realms.len())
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
        Ok(index)
    }

    pub fn queue_realm<'a>(&'a self, capture: &Capture, queue: u32) -> Result<&'a Realm, Error> {
        Ok(self.realm(self.queue_device(capture, queue)?))
    }

    pub fn wait_idle(&self) -> Result<(), Error> {
        for realm in &self.realms {
            realm.wait_idle()?;
        }
        Ok(())
    }

    pub fn name(&self) -> String {
        match self.realms.len() {
            1 => self.realms[0].name.clone(),
            _ => self
                .realms
                .iter()
                .map(|realm| realm.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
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

#[cfg(test)]
mod tests {
    use lampas_core::{GraphicsApi, ObjectId};
    use lampas_frame::Capture;
    use lampas_model::vulkan::{AccelerationStructure, Object};

    use super::validated_owner;
    use crate::error::Error;

    fn structure() -> ObjectId {
        ObjectId::from_raw(41)
    }

    fn capture_with(device: Option<u32>) -> Capture {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.objects.insert(
            structure(),
            device,
            "structure".to_owned(),
            Object::AccelerationStructure(AccelerationStructure::default()),
        );
        capture
    }

    #[test]
    fn validated_owner_requires_in_range_device_attribution() {
        assert_eq!(validated_owner(structure(), Some(1), 2).unwrap(), 1);
        assert!(matches!(
            validated_owner(structure(), None, 2),
            Err(Error::UnattributedObject(_))
        ));
        assert!(matches!(
            validated_owner(structure(), Some(2), 2),
            Err(Error::DeviceOutOfRange { .. })
        ));
        let capture = capture_with(Some(0));
        let owner = validated_owner(
            structure(),
            capture
                .objects
                .get(structure())
                .and_then(|entry| entry.device),
            1,
        );
        assert_eq!(owner.unwrap(), 0);
        let capture = capture_with(None);
        let owner = validated_owner(
            structure(),
            capture
                .objects
                .get(structure())
                .and_then(|entry| entry.device),
            1,
        );
        assert!(matches!(owner, Err(Error::UnattributedObject(_))));
    }
}
