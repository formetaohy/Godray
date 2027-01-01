use ash::vk;
use godray_core::{ObjectId, ObjectKind};

use crate::layer::state;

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

pub fn descriptor_heap_command_blocker_detail(function: &str, detail: Option<&str>) -> String {
    format!(
        "the captured program used {function}{}, whose descriptor heap contents godray cannot reconstruct, so the capture is marked unsupported",
        detail.unwrap_or("")
    )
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
        crate::layer::ffi::chain_find::<vk::DeviceGroupDeviceCreateInfo<'static>>(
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
