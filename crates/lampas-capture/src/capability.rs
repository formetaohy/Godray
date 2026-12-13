use std::ffi::{CStr, c_void};

use ash::vk;
use lampas_core::{ObjectId, ObjectKind};

use crate::state;

const DESCRIPTOR_HEAP_EXTENSIONS: [&[u8]; 2] =
    [b"VK_EXT_descriptor_heap", b"VK_KHR_descriptor_heap"];

const DEVICE_GROUP_SUBMIT: &str = "the captured program submitted work with vk device-group masks or semaphore device indices that reach a device other than the captured one; replay cannot route that submission, so the capture is marked unsupported";

const DEVICE_GROUP_BIND: &str = "the captured program bound memory with vk device-group indices that reach a device other than the captured one; replay would bind it to the wrong memory, so the capture is marked unsupported";

const DEVICE_GROUP_SPARSE: &str = "the captured program bound sparse memory across vk device-group devices; replay cannot reproduce the per-device binding, so the capture is marked unsupported";

const DEVICE_GROUP_PRESENT: &str = "the captured program presented with vk device-group masks that reach a device other than the captured one; replay cannot reproduce the presentation, so the capture is marked unsupported";

const DEVICE_GROUP_ACQUIRE: &str = "the captured program acquired a swapchain image for several vk device-group devices at once; replay cannot reproduce the acquisition, so the capture is marked unsupported";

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

pub fn device_group_count(p_next: *const c_void) -> u32 {
    let group = unsafe {
        crate::ffi::chain_find::<vk::DeviceGroupDeviceCreateInfo<'static>>(
            p_next,
            vk::StructureType::DEVICE_GROUP_DEVICE_CREATE_INFO.as_raw(),
        )
    };
    group.map_or(1, |group| unsafe { (*group).physical_device_count })
}

pub fn device_group_blocker(count: u32) -> Option<String> {
    (count > 1).then(|| {
        format!(
            "the captured program created a vk device group over {count} physical devices; lampas replays one physical device per realm and cannot reproduce device-group memory or multi-device submissions, so the capture is marked unsupported"
        )
    })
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
    if let Some(message) = device_group_blocker(device_group_count(info.p_next)) {
        state::blocker_now(message);
    }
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

pub fn submit_reaches_foreign_device(p_next: *const c_void) -> bool {
    let Some(info) = (unsafe {
        crate::ffi::chain_find::<vk::DeviceGroupSubmitInfo<'static>>(
            p_next,
            vk::StructureType::DEVICE_GROUP_SUBMIT_INFO.as_raw(),
        )
    }) else {
        return false;
    };
    let info = unsafe { &*info };
    indices_reach_foreign_device(
        info.p_wait_semaphore_device_indices,
        info.wait_semaphore_count,
    ) || indices_reach_foreign_device(
        info.p_signal_semaphore_device_indices,
        info.signal_semaphore_count,
    ) || masks_reach_foreign_device(
        info.p_command_buffer_device_masks,
        info.command_buffer_count,
    )
}

pub fn audit_submit(p_next: *const c_void) {
    if submit_reaches_foreign_device(p_next) {
        state::blocker_now(DEVICE_GROUP_SUBMIT.to_owned());
    }
}

pub fn bind_memory_reaches_foreign_device(p_next: *const c_void) -> bool {
    let buffer = unsafe {
        crate::ffi::chain_find::<vk::BindBufferMemoryDeviceGroupInfo<'static>>(
            p_next,
            vk::StructureType::BIND_BUFFER_MEMORY_DEVICE_GROUP_INFO.as_raw(),
        )
    };
    let buffer = buffer.is_some_and(|info| {
        let info = unsafe { &*info };
        indices_reach_foreign_device(info.p_device_indices, info.device_index_count)
    });
    let image = unsafe {
        crate::ffi::chain_find::<vk::BindImageMemoryDeviceGroupInfo<'static>>(
            p_next,
            vk::StructureType::BIND_IMAGE_MEMORY_DEVICE_GROUP_INFO.as_raw(),
        )
    };
    let image = image.is_some_and(|info| {
        let info = unsafe { &*info };
        indices_reach_foreign_device(info.p_device_indices, info.device_index_count)
            || info.split_instance_bind_region_count != 0
    });
    buffer || image
}

pub fn audit_bind_memory(p_next: *const c_void) {
    if bind_memory_reaches_foreign_device(p_next) {
        state::blocker_now(DEVICE_GROUP_BIND.to_owned());
    }
}

pub fn bind_sparse_reaches_foreign_device(p_next: *const c_void) -> bool {
    let Some(info) = (unsafe {
        crate::ffi::chain_find::<vk::DeviceGroupBindSparseInfo<'static>>(
            p_next,
            vk::StructureType::DEVICE_GROUP_BIND_SPARSE_INFO.as_raw(),
        )
    }) else {
        return false;
    };
    let info = unsafe { &*info };
    info.resource_device_index != 0 || info.memory_device_index != 0
}

pub fn audit_bind_sparse(p_next: *const c_void) {
    if bind_sparse_reaches_foreign_device(p_next) {
        state::blocker_now(DEVICE_GROUP_SPARSE.to_owned());
    }
}

pub fn present_reaches_foreign_device(p_next: *const c_void) -> bool {
    let Some(info) = (unsafe {
        crate::ffi::chain_find::<vk::DeviceGroupPresentInfoKHR<'static>>(
            p_next,
            vk::StructureType::DEVICE_GROUP_PRESENT_INFO_KHR.as_raw(),
        )
    }) else {
        return false;
    };
    let info = unsafe { &*info };
    masks_reach_foreign_device(info.p_device_masks, info.swapchain_count)
}

pub fn audit_present(p_next: *const c_void) {
    if present_reaches_foreign_device(p_next) {
        state::blocker_now(DEVICE_GROUP_PRESENT.to_owned());
    }
}

pub fn acquire_reaches_foreign_device(device_mask: u32) -> bool {
    device_mask & !1 != 0
}

pub fn audit_acquire(device_mask: u32) {
    if acquire_reaches_foreign_device(device_mask) {
        state::blocker_now(DEVICE_GROUP_ACQUIRE.to_owned());
    }
}

fn indices_reach_foreign_device(indices: *const u32, count: u32) -> bool {
    if indices.is_null() || count == 0 {
        return false;
    }
    unsafe { std::slice::from_raw_parts(indices, count as usize) }
        .iter()
        .any(|index| *index != 0)
}

fn masks_reach_foreign_device(masks: *const u32, count: u32) -> bool {
    if masks.is_null() || count == 0 {
        return false;
    }
    unsafe { std::slice::from_raw_parts(masks, count as usize) }
        .iter()
        .any(|mask| *mask != 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;

    fn physical_devices() -> [vk::PhysicalDevice; 2] {
        [
            vk::PhysicalDevice::from_raw(0x1000),
            vk::PhysicalDevice::from_raw(0x2000),
        ]
    }

    #[test]
    fn device_group_count_reads_the_chained_create_info() {
        let devices = physical_devices();
        let mut group = vk::DeviceGroupDeviceCreateInfo::default().physical_devices(&devices);
        let info = vk::DeviceCreateInfo::default().push_next(&mut group);
        assert_eq!(device_group_count(info.p_next), 2);
        assert!(device_group_blocker(2).is_some());
        let single_devices = [devices[0]];
        let mut single_group =
            vk::DeviceGroupDeviceCreateInfo::default().physical_devices(&single_devices);
        let single = vk::DeviceCreateInfo::default().push_next(&mut single_group);
        assert_eq!(device_group_count(single.p_next), 1);
        assert!(device_group_blocker(1).is_none());
        assert_eq!(device_group_count(std::ptr::null()), 1);
    }

    #[test]
    fn submit_group_blocks_only_masks_and_indices_beyond_the_captured_device() {
        let own_masks = [1u32, 1];
        let foreign_masks = [1u32, 3];
        let own = vk::DeviceGroupSubmitInfo::default()
            .command_buffer_device_masks(&own_masks)
            .wait_semaphore_device_indices(&[0u32])
            .signal_semaphore_device_indices(&[0u32]);
        assert!(!submit_reaches_foreign_device(
            (&own as *const vk::DeviceGroupSubmitInfo<'_>).cast()
        ));
        let foreign =
            vk::DeviceGroupSubmitInfo::default().command_buffer_device_masks(&foreign_masks);
        assert!(submit_reaches_foreign_device(
            (&foreign as *const vk::DeviceGroupSubmitInfo<'_>).cast()
        ));
        let foreign_wait =
            vk::DeviceGroupSubmitInfo::default().wait_semaphore_device_indices(&[1u32]);
        assert!(submit_reaches_foreign_device(
            (&foreign_wait as *const vk::DeviceGroupSubmitInfo<'_>).cast()
        ));
        assert!(!submit_reaches_foreign_device(std::ptr::null()));
    }

    #[test]
    fn memory_bind_group_blocks_foreign_indices_and_split_regions() {
        let own = vk::BindBufferMemoryDeviceGroupInfo::default().device_indices(&[0u32]);
        assert!(!bind_memory_reaches_foreign_device(
            (&own as *const vk::BindBufferMemoryDeviceGroupInfo<'_>).cast()
        ));
        let foreign = vk::BindBufferMemoryDeviceGroupInfo::default().device_indices(&[2u32]);
        assert!(bind_memory_reaches_foreign_device(
            (&foreign as *const vk::BindBufferMemoryDeviceGroupInfo<'_>).cast()
        ));
        let regions = [vk::Rect2D::default()];
        let split =
            vk::BindImageMemoryDeviceGroupInfo::default().split_instance_bind_regions(&regions);
        assert!(bind_memory_reaches_foreign_device(
            (&split as *const vk::BindImageMemoryDeviceGroupInfo<'_>).cast()
        ));
    }

    #[test]
    fn sparse_and_present_groups_block_foreign_targets() {
        let own = vk::DeviceGroupBindSparseInfo::default()
            .resource_device_index(0)
            .memory_device_index(0);
        assert!(!bind_sparse_reaches_foreign_device(
            (&own as *const vk::DeviceGroupBindSparseInfo<'_>).cast()
        ));
        let foreign = vk::DeviceGroupBindSparseInfo::default().memory_device_index(1);
        assert!(bind_sparse_reaches_foreign_device(
            (&foreign as *const vk::DeviceGroupBindSparseInfo<'_>).cast()
        ));
        let own_present = vk::DeviceGroupPresentInfoKHR::default().device_masks(&[1u32]);
        assert!(!present_reaches_foreign_device(
            (&own_present as *const vk::DeviceGroupPresentInfoKHR<'_>).cast()
        ));
        let foreign_present = vk::DeviceGroupPresentInfoKHR::default().device_masks(&[5u32]);
        assert!(present_reaches_foreign_device(
            (&foreign_present as *const vk::DeviceGroupPresentInfoKHR<'_>).cast()
        ));
        assert!(!acquire_reaches_foreign_device(1));
        assert!(acquire_reaches_foreign_device(2));
    }

    #[test]
    fn descriptor_heap_extension_names_block_capture() {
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

    #[test]
    fn external_sync_messages_name_the_object_and_function() {
        let export = external_sync_blocker(
            ExternalSync::Export,
            ObjectKind::Semaphore,
            Some(ObjectId::from_raw(7)),
            "vkGetSemaphoreFdKHR",
        );
        assert!(export.contains("exported semaphore #7 through vkGetSemaphoreFdKHR"));
        assert!(export.contains("external wait"));
        let import = external_sync_blocker(
            ExternalSync::Import,
            ObjectKind::Fence,
            Some(ObjectId::from_raw(3)),
            "vkImportFenceWin32HandleKHR",
        );
        assert!(import.contains("imported fence #3 through vkImportFenceWin32HandleKHR"));
        assert!(import.contains("originates outside the capture"));
        let untracked = external_sync_blocker(
            ExternalSync::Import,
            ObjectKind::Semaphore,
            None,
            "vkImportSemaphoreFdKHR",
        );
        assert!(untracked.contains("semaphore created outside the capture"));
    }
}
