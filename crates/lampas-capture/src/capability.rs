use std::ffi::CStr;

use ash::vk;
use lampas_core::{ObjectId, ObjectKind};

use crate::state;

const DESCRIPTOR_HEAP_EXTENSIONS: [&[u8]; 2] =
    [b"VK_EXT_descriptor_heap", b"VK_KHR_descriptor_heap"];

#[derive(Clone, Copy)]
pub enum ExternalSync {
    Export,
    Import,
}

impl ExternalSync {
    fn phrase(self) -> &'static str {
        match self {
            Self::Export => "exported",
            Self::Import => "imported",
        }
    }

    fn consequence(self) -> &'static str {
        match self {
            Self::Export => {
                "the external wait that consumes that signal lies outside the capture, so replay cannot reproduce the synchronization"
            }
            Self::Import => {
                "its signal originates outside the capture, so replay would wait for a signal that never arrives"
            }
        }
    }
}

pub fn external_sync_blocker(
    effect: ExternalSync,
    kind: ObjectKind,
    id: Option<ObjectId>,
    function: &str,
) -> String {
    let target = match id {
        Some(id) => format!("#{id}"),
        None => "created outside the capture".to_owned(),
    };
    format!(
        "the captured program {} {} {target} through {function}; {}, and the capture is marked unsupported",
        effect.phrase(),
        kind.name(),
        effect.consequence()
    )
}

pub fn descriptor_heap_extension(info: &vk::DeviceCreateInfo<'_>) -> Option<&'static str> {
    if info.pp_enabled_extension_names.is_null() {
        return None;
    }
    let names = unsafe {
        std::slice::from_raw_parts(
            info.pp_enabled_extension_names,
            info.enabled_extension_count as usize,
        )
    };
    names.iter().find_map(|name| {
        if name.is_null() {
            return None;
        }
        let name = unsafe { CStr::from_ptr(*name) }.to_bytes();
        DESCRIPTOR_HEAP_EXTENSIONS
            .iter()
            .copied()
            .find(|known| *known == name)
            .map(|known| std::str::from_utf8(known).expect("extension names are ascii"))
    })
}

pub fn descriptor_heap_command_blocker_detail(function: &str, detail: Option<&str>) -> String {
    format!(
        "the captured program used {function}{}, whose descriptor heap contents lampas cannot reconstruct, so the capture is marked unsupported",
        detail.unwrap_or("")
    )
}

pub fn audit_device_create(info: &vk::DeviceCreateInfo<'_>) {
    if let Some(name) = descriptor_heap_extension(info) {
        state::warning_now(format!(
            "the captured program enabled {name}; resource descriptor types other than buffer, texel, image and acceleration structure will mark the capture unsupported"
        ));
    }
}

pub fn audit_descriptor_heap_command_detail(function: &str, detail: Option<String>) {
    state::blocker_now(descriptor_heap_command_blocker_detail(
        function,
        detail.as_deref(),
    ));
}

pub fn device_group_physical_devices(
    info: &vk::DeviceCreateInfo<'_>,
) -> Option<Vec<vk::PhysicalDevice>> {
    let pointer = unsafe {
        crate::ffi::chain_find::<vk::DeviceGroupDeviceCreateInfo<'static>>(
            info.p_next,
            vk::StructureType::DEVICE_GROUP_DEVICE_CREATE_INFO.as_raw(),
        )
    }?;
    let group = unsafe { &*pointer };
    if group.p_physical_devices.is_null() || group.physical_device_count == 0 {
        return Some(Vec::new());
    }
    Some(
        unsafe {
            std::slice::from_raw_parts(
                group.p_physical_devices,
                group.physical_device_count as usize,
            )
        }
        .to_vec(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;

    #[test]
    fn descriptor_heap_extension_and_device_group_extraction_follow_capture_scope() {
        let devices = [
            vk::PhysicalDevice::from_raw(0x1000),
            vk::PhysicalDevice::from_raw(0x2000),
        ];
        let mut group = vk::DeviceGroupDeviceCreateInfo::default().physical_devices(&devices);
        let info = vk::DeviceCreateInfo::default().push_next(&mut group);
        assert_eq!(device_group_physical_devices(&info), Some(devices.to_vec()));
        let plain = vk::DeviceCreateInfo::default();
        assert_eq!(device_group_physical_devices(&plain), None);

        let ext = [c"VK_EXT_descriptor_heap".as_ptr()];
        let info = vk::DeviceCreateInfo::default().enabled_extension_names(&ext);
        assert_eq!(
            descriptor_heap_extension(&info),
            Some("VK_EXT_descriptor_heap")
        );
        let khr = [c"VK_KHR_descriptor_heap".as_ptr()];
        let info = vk::DeviceCreateInfo::default().enabled_extension_names(&khr);
        assert_eq!(
            descriptor_heap_extension(&info),
            Some("VK_KHR_descriptor_heap")
        );
        let other = [c"VK_KHR_swapchain".as_ptr()];
        let info = vk::DeviceCreateInfo::default().enabled_extension_names(&other);
        assert!(descriptor_heap_extension(&info).is_none());
        assert!(
            descriptor_heap_command_blocker_detail("vkCmdBindResourceHeapEXT", None)
                .contains("cannot reconstruct")
        );
        assert!(
            descriptor_heap_command_blocker_detail(
                "vkCmdPushDataEXT",
                Some(" (offset 16, 32 bytes)")
            )
            .contains("vkCmdPushDataEXT (offset 16, 32 bytes)")
        );
    }
}
