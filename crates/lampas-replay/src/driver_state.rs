use std::ffi::c_void;

use ash::vk;
use lampas_model::vulkan::DriverState;

use crate::error::Error;

pub const EXTENSION: &str = "VK_NV_application_driver_state";

const STRUCTURE_TYPE_PHYSICAL_DEVICE_APPLICATION_DRIVER_STATE_FEATURES_NV: i32 = 1_000_432_000;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_APPLICATION_DRIVER_STATE_PROPERTIES_NV: i32 = 1_000_432_001;
const STRUCTURE_TYPE_APPLICATION_DRIVER_STATE_RESTORE_INFO_NV: i32 = 1_000_432_002;
const ERROR_INCOMPATIBLE_APPLICATION_DRIVER_STATE_NV: i32 = -1_000_432_000;

#[repr(C)]
struct FeaturesRaw {
    s_type: i32,
    p_next: *const c_void,
    application_driver_state: u32,
}

#[repr(C)]
struct PropertiesRaw {
    s_type: i32,
    p_next: *const c_void,
    driver_state_compat_uuid: [u8; 16],
}

#[repr(C)]
struct RestoreInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    restore_data_size: usize,
    restore_data: *const c_void,
}

type FnRestore = unsafe extern "system" fn(vk::PhysicalDevice, *const RestoreInfoRaw) -> vk::Result;

pub enum Restore {
    Restored,
    Unsupported(&'static str),
    Incompatible { actual: [u8; 16] },
}

pub fn restore(
    entry: &ash::Entry,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    state: &DriverState,
) -> Result<Restore, Error> {
    let properties_pointer = unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkGetPhysicalDeviceProperties2".as_ptr(),
        )
    }
    .or_else(|| unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkGetPhysicalDeviceProperties2KHR".as_ptr(),
        )
    });
    let Some(properties_pointer) = properties_pointer else {
        return Ok(Restore::Unsupported(
            "this loader exposes no vkGetPhysicalDeviceProperties2 entry point",
        ));
    };
    let features_pointer = unsafe {
        entry.get_instance_proc_addr(instance.handle(), c"vkGetPhysicalDeviceFeatures2".as_ptr())
    }
    .or_else(|| unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkGetPhysicalDeviceFeatures2KHR".as_ptr(),
        )
    });
    let Some(features_pointer) = features_pointer else {
        return Ok(Restore::Unsupported(
            "this loader exposes no vkGetPhysicalDeviceFeatures2 entry point",
        ));
    };
    let restore_pointer = unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkRestoreApplicationDriverStateNV".as_ptr(),
        )
    };
    let Some(restore_pointer) = restore_pointer else {
        return Ok(Restore::Unsupported(
            "this loader exposes no vkRestoreApplicationDriverStateNV entry point",
        ));
    };
    let features2: vk::PFN_vkGetPhysicalDeviceFeatures2 =
        unsafe { std::mem::transmute(features_pointer) };
    let properties2: vk::PFN_vkGetPhysicalDeviceProperties2 =
        unsafe { std::mem::transmute(properties_pointer) };
    let restore_fn: FnRestore = unsafe { std::mem::transmute(restore_pointer) };
    let mut features = FeaturesRaw {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_APPLICATION_DRIVER_STATE_FEATURES_NV,
        p_next: std::ptr::null(),
        application_driver_state: 0,
    };
    let mut features_info = vk::PhysicalDeviceFeatures2 {
        p_next: (&raw mut features).cast(),
        ..Default::default()
    };
    unsafe { features2(physical, (&raw mut features_info).cast()) };
    if features.application_driver_state == 0 {
        return Ok(Restore::Unsupported(
            "this physical device does not report the applicationDriverState feature",
        ));
    }
    let mut properties = PropertiesRaw {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_APPLICATION_DRIVER_STATE_PROPERTIES_NV,
        p_next: std::ptr::null(),
        driver_state_compat_uuid: [0; 16],
    };
    let mut properties_info = vk::PhysicalDeviceProperties2 {
        p_next: (&raw mut properties).cast(),
        ..Default::default()
    };
    unsafe { properties2(physical, (&raw mut properties_info).cast()) };
    if properties.driver_state_compat_uuid != state.compat_uuid {
        return Ok(Restore::Incompatible {
            actual: properties.driver_state_compat_uuid,
        });
    }
    if state.data.is_empty() {
        return Ok(Restore::Restored);
    }
    let info = RestoreInfoRaw {
        s_type: STRUCTURE_TYPE_APPLICATION_DRIVER_STATE_RESTORE_INFO_NV,
        p_next: std::ptr::null(),
        restore_data_size: state.data.len(),
        restore_data: state.data.as_ptr().cast(),
    };
    let result = unsafe { restore_fn(physical, &info) };
    if result == vk::Result::SUCCESS {
        return Ok(Restore::Restored);
    }
    if result.as_raw() == ERROR_INCOMPATIBLE_APPLICATION_DRIVER_STATE_NV {
        return Ok(Restore::Incompatible {
            actual: properties.driver_state_compat_uuid,
        });
    }
    Err(Error::ApplicationDriverState(result.as_raw()))
}

pub fn uuid_text(uuid: &[u8; 16]) -> String {
    let mut text = String::with_capacity(32);
    for byte in uuid {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_state_restore_structures_match_the_vulkan_abi() {
        assert_eq!(size_of::<FeaturesRaw>(), 24);
        assert_eq!(size_of::<PropertiesRaw>(), 32);
        assert_eq!(size_of::<RestoreInfoRaw>(), 32);
        assert_eq!(std::mem::offset_of!(RestoreInfoRaw, restore_data), 24);
        assert_eq!(uuid_text(&[0x0a; 16]), "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a");
    }
}
