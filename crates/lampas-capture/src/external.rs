use ash::vk::{self, Handle};
use lampas_core::ObjectKind;

use crate::capability::{self, ExternalSync};
use crate::state;

fn unmodeled_handle_type(handle_type: u32, function: &str) -> bool {
    if lampas_model::vulkan::SemaphoreExternal::handle_kind(handle_type).is_some() {
        return false;
    }
    state::blocker_now(format!(
        "{function} used external semaphore handle type {handle_type:#x}, whose handle lineage lampas cannot tell apart from other external semaphore backends, so the capture is marked unsupported"
    ));
    true
}

fn note(effect: ExternalSync, kind: ObjectKind, handle: usize, function: &str) {
    if !state::tables().capturing() || handle == 0 {
        return;
    }
    let id = state::object_id_of(kind, handle);
    state::blocker_now(capability::external_sync_blocker(
        effect,
        kind,
        (!id.is_none()).then_some(id),
        function,
    ));
}

pub unsafe extern "system" fn get_semaphore_win32_handle(
    device: vk::Device,
    info: *const vk::SemaphoreGetWin32HandleInfoKHR<'_>,
    handle: *mut vk::HANDLE,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(
        next.get_semaphore_win32_handle,
        "vkGetSemaphoreWin32HandleKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, info, handle) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let semaphore = unsafe { (*info).semaphore };
        let id = state::object_id_of(ObjectKind::Semaphore, semaphore.as_raw() as usize);
        let exported = if handle.is_null() {
            false
        } else {
            let handle = unsafe { *handle } as usize;
            let handle_type = unsafe { (*info).handle_type.as_raw() };
            if unmodeled_handle_type(handle_type, "vkGetSemaphoreWin32HandleKHR") {
                false
            } else {
                let kind = lampas_model::vulkan::SemaphoreExternal::handle_kind(handle_type)
                    .expect("checked handle type");
                let recorded = state::note_semaphore_export(kind, handle, id);
                if recorded {
                    state::record_semaphore_external(lampas_model::vulkan::SemaphoreExternal {
                        exported: state::resolve_semaphore_alias(id),
                        imported: None,
                        handle_kind: kind,
                        handle: handle as u64,
                    });
                }
                recorded
            }
        };
        if !exported {
            note(
                ExternalSync::Export,
                ObjectKind::Semaphore,
                semaphore.as_raw() as usize,
                "vkGetSemaphoreWin32HandleKHR",
            );
        }
    }
    result
}

pub unsafe extern "system" fn get_semaphore_fd(
    device: vk::Device,
    info: *const vk::SemaphoreGetFdInfoKHR<'_>,
    fd: *mut std::ffi::c_int,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(next.get_semaphore_fd, "vkGetSemaphoreFdKHR") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, info, fd) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let semaphore = unsafe { (*info).semaphore };
        let id = state::object_id_of(ObjectKind::Semaphore, semaphore.as_raw() as usize);
        let exported = if fd.is_null() {
            false
        } else {
            let value = unsafe { *fd };
            let handle = value as usize;
            let handle_type = unsafe { (*info).handle_type.as_raw() };
            if unmodeled_handle_type(handle_type, "vkGetSemaphoreFdKHR") {
                false
            } else if value >= 0 {
                let kind = lampas_model::vulkan::SemaphoreExternal::handle_kind(handle_type)
                    .expect("checked handle type");
                let recorded = state::note_semaphore_export(kind, handle, id);
                if recorded {
                    state::record_semaphore_external(lampas_model::vulkan::SemaphoreExternal {
                        exported: state::resolve_semaphore_alias(id),
                        imported: None,
                        handle_kind: kind,
                        handle: handle as u64,
                    });
                }
                recorded
            } else {
                false
            }
        };
        if !exported {
            note(
                ExternalSync::Export,
                ObjectKind::Semaphore,
                semaphore.as_raw() as usize,
                "vkGetSemaphoreFdKHR",
            );
        }
    }
    result
}

pub unsafe extern "system" fn import_semaphore_win32_handle(
    device: vk::Device,
    info: *const vk::ImportSemaphoreWin32HandleInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(import) = state::next_function(
        next.import_semaphore_win32_handle,
        "vkImportSemaphoreWin32HandleKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { import(device, info) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let semaphore = unsafe { (*info).semaphore };
        let id = state::object_id_of(ObjectKind::Semaphore, semaphore.as_raw() as usize);
        let handle = unsafe { (*info).handle } as usize;
        let handle_type = unsafe { (*info).handle_type.as_raw() };
        let paired = if unmodeled_handle_type(handle_type, "vkImportSemaphoreWin32HandleKHR") {
            false
        } else {
            let kind = lampas_model::vulkan::SemaphoreExternal::handle_kind(handle_type)
                .expect("checked handle type");
            if state::note_semaphore_import(kind, handle, id) {
                state::record_semaphore_external(lampas_model::vulkan::SemaphoreExternal {
                    exported: state::resolve_semaphore_alias(id),
                    imported: Some(id),
                    handle_kind: kind,
                    handle: handle as u64,
                });
                true
            } else {
                false
            }
        };
        if !paired {
            note(
                ExternalSync::Import,
                ObjectKind::Semaphore,
                semaphore.as_raw() as usize,
                "vkImportSemaphoreWin32HandleKHR",
            );
        }
    }
    result
}

pub unsafe extern "system" fn import_semaphore_fd(
    device: vk::Device,
    info: *const vk::ImportSemaphoreFdInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(import) = state::next_function(next.import_semaphore_fd, "vkImportSemaphoreFdKHR")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { import(device, info) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let semaphore = unsafe { (*info).semaphore };
        let id = state::object_id_of(ObjectKind::Semaphore, semaphore.as_raw() as usize);
        let fd = unsafe { (*info).fd };
        let handle_type = unsafe { (*info).handle_type.as_raw() };
        let paired = if unmodeled_handle_type(handle_type, "vkImportSemaphoreFdKHR") {
            false
        } else if fd >= 0 {
            let kind = lampas_model::vulkan::SemaphoreExternal::handle_kind(handle_type)
                .expect("checked handle type");
            if state::note_semaphore_import(kind, fd as usize, id) {
                state::record_semaphore_external(lampas_model::vulkan::SemaphoreExternal {
                    exported: state::resolve_semaphore_alias(id),
                    imported: Some(id),
                    handle_kind: kind,
                    handle: fd as u64,
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        if !paired {
            note(
                ExternalSync::Import,
                ObjectKind::Semaphore,
                semaphore.as_raw() as usize,
                "vkImportSemaphoreFdKHR",
            );
        }
    }
    result
}

pub unsafe extern "system" fn get_fence_win32_handle(
    device: vk::Device,
    info: *const vk::FenceGetWin32HandleInfoKHR<'_>,
    handle: *mut vk::HANDLE,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(next.get_fence_win32_handle, "vkGetFenceWin32HandleKHR")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, info, handle) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let fence = unsafe { (*info).fence };
        note(
            ExternalSync::Export,
            ObjectKind::Fence,
            fence.as_raw() as usize,
            "vkGetFenceWin32HandleKHR",
        );
    }
    result
}

pub unsafe extern "system" fn get_fence_fd(
    device: vk::Device,
    info: *const vk::FenceGetFdInfoKHR<'_>,
    fd: *mut std::ffi::c_int,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(next.get_fence_fd, "vkGetFenceFdKHR") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, info, fd) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let fence = unsafe { (*info).fence };
        note(
            ExternalSync::Export,
            ObjectKind::Fence,
            fence.as_raw() as usize,
            "vkGetFenceFdKHR",
        );
    }
    result
}

pub unsafe extern "system" fn import_fence_win32_handle(
    device: vk::Device,
    info: *const vk::ImportFenceWin32HandleInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(import) = state::next_function(
        next.import_fence_win32_handle,
        "vkImportFenceWin32HandleKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { import(device, info) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let fence = unsafe { (*info).fence };
        note(
            ExternalSync::Import,
            ObjectKind::Fence,
            fence.as_raw() as usize,
            "vkImportFenceWin32HandleKHR",
        );
    }
    result
}

pub unsafe extern "system" fn import_fence_fd(
    device: vk::Device,
    info: *const vk::ImportFenceFdInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(import) = state::next_function(next.import_fence_fd, "vkImportFenceFdKHR") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { import(device, info) };
    if result == vk::Result::SUCCESS && !info.is_null() {
        let fence = unsafe { (*info).fence };
        note(
            ExternalSync::Import,
            ObjectKind::Fence,
            fence.as_raw() as usize,
            "vkImportFenceFdKHR",
        );
    }
    result
}

#[cfg(test)]
mod tests {
    use lampas_model::vulkan::SemaphoreExternal;

    #[test]
    fn external_semaphore_handle_types_keep_distinct_lineages() {
        assert_eq!(
            SemaphoreExternal::handle_kind(1),
            Some(SemaphoreExternal::HANDLE_OPAQUE_FD)
        );
        assert_eq!(
            SemaphoreExternal::handle_kind(2),
            Some(SemaphoreExternal::HANDLE_WIN32)
        );
        assert_eq!(
            SemaphoreExternal::handle_kind(4),
            Some(SemaphoreExternal::HANDLE_WIN32_KMT)
        );
        assert_eq!(
            SemaphoreExternal::handle_kind(8),
            Some(SemaphoreExternal::HANDLE_D3D12_FENCE)
        );
        assert_eq!(
            SemaphoreExternal::handle_kind(16),
            Some(SemaphoreExternal::HANDLE_SYNC_FD)
        );
        assert_eq!(
            SemaphoreExternal::handle_kind(256),
            Some(SemaphoreExternal::HANDLE_DRM_SYNCOBJ)
        );
        assert_eq!(SemaphoreExternal::handle_kind(32), None);
        assert_eq!(SemaphoreExternal::handle_kind(128), None);
    }
}
