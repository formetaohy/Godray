use std::ffi::c_void;

use ash::vk;
use lampas_model::Record;
use lampas_model::vulkan::{DriverState, MAX_DRIVER_STATE_BYTES};

use crate::state;

pub const EXTENSION: &std::ffi::CStr = c"VK_NV_application_driver_state";

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_APPLICATION_DRIVER_STATE_FEATURES_NV: i32 = 1_000_432_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_APPLICATION_DRIVER_STATE_PROPERTIES_NV: i32 =
    1_000_432_001;
const ERROR_NOT_ENOUGH_SPACE_KHR: i32 = -1_000_483_000;

#[repr(C)]
pub struct FeaturesRaw {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub application_driver_state: u32,
}

#[repr(C)]
pub struct PropertiesRaw {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub driver_state_compat_uuid: [u8; 16],
}

pub fn capture(instance: vk::Instance, devices: &[vk::PhysicalDevice]) {
    if !state::tables().capturing() || devices.is_empty() {
        return;
    }
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    let Some(query_data) = next.get_application_driver_state_data else {
        return;
    };
    let Some(features2) = next.get_physical_device_features2 else {
        return;
    };
    let Some(properties2) = next.get_physical_device_properties2 else {
        return;
    };
    for &device in devices {
        let Some(index) = state::claim_driver_state_shared(device) else {
            continue;
        };
        let mut features = FeaturesRaw {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_APPLICATION_DRIVER_STATE_FEATURES_NV,
            p_next: std::ptr::null(),
            application_driver_state: 0,
        };
        let mut features_info = vk::PhysicalDeviceFeatures2 {
            p_next: (&raw mut features).cast(),
            ..Default::default()
        };
        unsafe { features2(device, (&raw mut features_info).cast()) };
        if features.application_driver_state != vk::TRUE {
            continue;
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
        unsafe { properties2(device, (&raw mut properties_info).cast()) };
        match read(query_data, device) {
            Ok(data) if !data.is_empty() => {
                state::tables().push_meta_record(Record::DriverState(DriverState {
                    physical_device: index,
                    compat_uuid: properties.driver_state_compat_uuid,
                    data,
                }))
            }
            Ok(_) => {}
            Err(message) => state::warning_now(format!(
                "application driver state for physical device {index} was not captured: {message}"
            )),
        }
    }
}

fn read(
    query: crate::ffi::FnGetApplicationDriverStateData,
    device: vk::PhysicalDevice,
) -> Result<Vec<u8>, String> {
    let mut size = 0usize;
    let result = unsafe { query(device, &mut size, std::ptr::null_mut()) };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "vkGetApplicationDriverStateDataNV size query returned {}",
            result.as_raw()
        ));
    }
    if size == 0 {
        return Ok(Vec::new());
    }
    for _ in 0..2 {
        if size > MAX_DRIVER_STATE_BYTES {
            return Err(format!(
                "the driver state blob holds {size} bytes, above the {MAX_DRIVER_STATE_BYTES} byte limit"
            ));
        }
        let mut data = vec![0u8; size];
        let mut actual = size;
        let result = unsafe { query(device, &mut actual, data.as_mut_ptr().cast()) };
        if result == vk::Result::SUCCESS {
            if actual > size {
                return Err(format!(
                    "vkGetApplicationDriverStateDataNV wrote {actual} bytes into a {size} byte buffer"
                ));
            }
            data.truncate(actual);
            return Ok(data);
        }
        if result.as_raw() == ERROR_NOT_ENOUGH_SPACE_KHR && actual > size {
            size = actual;
            continue;
        }
        return Err(format!(
            "vkGetApplicationDriverStateDataNV returned {} with a {size} byte buffer",
            result.as_raw()
        ));
    }
    Err("vkGetApplicationDriverStateDataNV kept asking for a larger buffer".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_state_raw_structures_match_the_vulkan_abi() {
        assert_eq!(size_of::<FeaturesRaw>(), 24);
        assert_eq!(align_of::<FeaturesRaw>(), 8);
        assert_eq!(size_of::<PropertiesRaw>(), 32);
        assert_eq!(align_of::<PropertiesRaw>(), 8);
        assert_eq!(
            std::mem::offset_of!(FeaturesRaw, application_driver_state),
            16
        );
        assert_eq!(
            std::mem::offset_of!(PropertiesRaw, driver_state_compat_uuid),
            16
        );
        assert_eq!(EXTENSION.to_bytes(), b"VK_NV_application_driver_state");
    }
}
