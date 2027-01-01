use std::collections::BTreeMap;
use std::ffi::c_void;

use windows::core::{GUID, HRESULT};

pub(crate) unsafe fn raw_add_ref(inner: *mut c_void) -> u32 {
    let original = unsafe { *(inner as *const *const usize) };
    let add_ref: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(*original.add(1)) };
    unsafe { add_ref(inner) }
}

pub(crate) unsafe fn raw_release(inner: *mut c_void) -> u32 {
    let original = unsafe { *(inner as *const *const usize) };
    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(*original.add(2)) };
    unsafe { release(inner) }
}

pub(crate) unsafe fn raw_query_interface(inner: *mut c_void, iid: &GUID) -> bool {
    let output = unsafe { raw_query_interface_object(inner, iid) };
    if let Some(output) = output {
        unsafe { raw_release(output) };
        true
    } else {
        false
    }
}

pub(crate) unsafe fn raw_query_interface_object(
    inner: *mut c_void,
    iid: &GUID,
) -> Option<*mut c_void> {
    let original = unsafe { *(inner as *const *const usize) };
    let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(*original) };
    let mut output: *mut c_void = std::ptr::null_mut();
    let result = unsafe { query(inner, iid, &mut output) };
    if result.0 < 0 || output.is_null() {
        None
    } else {
        Some(output)
    }
}

pub(crate) fn bump_content_generation(generations: &mut BTreeMap<u32, u64>, resource: u32) {
    if resource == 0 {
        return;
    }
    let entry = generations.entry(resource).or_insert(0);
    *entry = entry.saturating_add(1);
}

pub(crate) fn validate_access_stage(
    stage: &mut godray_shader::access_trace::StageAccess,
    static_access: Option<&godray_shader::access::AccessSet>,
) {
    if stage.unresolved {
        return;
    }
    let Some(access) = static_access.filter(|access| access.complete) else {
        stage.unresolved = true;
        return;
    };
    for entry in &stage.bindings {
        let Some(register) = entry.binding.binding.checked_add(entry.element) else {
            stage.unresolved = true;
            return;
        };
        let Some(role) = access.access(entry.binding.class, entry.binding.space, register) else {
            stage.unresolved = true;
            return;
        };
        if (entry.access.read && !role.read) || (entry.access.write && !role.write) {
            stage.unresolved = true;
            return;
        }
    }
}
