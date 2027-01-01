use std::ffi::{CStr, c_char, c_void};

use ash::vk::{self, Handle};
use godray_model::{DiagnosticMessage, DiagnosticSeverity};

fn text(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
}

fn severity(flags: vk::DebugUtilsMessageSeverityFlagsEXT) -> DiagnosticSeverity {
    if flags.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        DiagnosticSeverity::Error
    } else if flags.contains(vk::DebugUtilsMessageSeverityFlagsEXT::WARNING) {
        DiagnosticSeverity::Warning
    } else if flags.contains(vk::DebugUtilsMessageSeverityFlagsEXT::INFO) {
        DiagnosticSeverity::Info
    } else {
        DiagnosticSeverity::Verbose
    }
}

fn category(types: vk::DebugUtilsMessageTypeFlagsEXT) -> &'static str {
    if types.contains(vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION) {
        "validation"
    } else if types.contains(vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE) {
        "performance"
    } else if types.contains(vk::DebugUtilsMessageTypeFlagsEXT::DEVICE_ADDRESS_BINDING) {
        "device-address-binding"
    } else {
        "general"
    }
}

unsafe extern "system" fn callback(
    severity_flags: vk::DebugUtilsMessageSeverityFlagsEXT,
    types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user_data: *mut c_void,
) -> vk::Bool32 {
    if data.is_null() {
        return vk::FALSE;
    }
    let data = unsafe { &*data };
    let table = crate::layer::state::tables();
    let mut recording = None;
    let mut command = None;
    if !data.p_objects.is_null() && data.object_count > 0 {
        let objects =
            unsafe { std::slice::from_raw_parts(data.p_objects, data.object_count as usize) };
        for object in objects {
            if object.object_type != vk::ObjectType::COMMAND_BUFFER {
                continue;
            }
            if let Ok(command_buffers) = table.command_buffers.try_read()
                && let Some(entry) = command_buffers.get(&(object.object_handle as usize))
            {
                recording = Some(entry.recording);
                if let Some(recording) = &entry.entry
                    && let Ok(buffer) = recording.try_lock()
                {
                    command = Some(buffer.commands);
                }
            }
            break;
        }
    }
    let id_name = text(data.p_message_id_name);
    let id = if id_name.is_empty() {
        data.message_id_number.to_string()
    } else {
        id_name
    };
    table.push_diagnostic(DiagnosticMessage {
        frame: table.diagnostic_frame(),
        event: None,
        recording,
        command,
        severity: severity(severity_flags),
        category: category(types).to_owned(),
        id,
        message: text(data.p_message),
    });
    vk::FALSE
}

pub unsafe fn create_messenger(
    get_instance_proc_addr: crate::layer::ffi::GetInstanceProcAddr,
    instance: vk::Instance,
) -> Option<vk::DebugUtilsMessengerEXT> {
    let create = unsafe {
        crate::layer::ffi::instance_function_optional::<vk::PFN_vkCreateDebugUtilsMessengerEXT>(
            get_instance_proc_addr,
            instance,
            c"vkCreateDebugUtilsMessengerEXT",
        )
    }?;
    let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
        .message_severity(
            vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING
                | vk::DebugUtilsMessageSeverityFlagsEXT::INFO
                | vk::DebugUtilsMessageSeverityFlagsEXT::VERBOSE,
        )
        .message_type(
            vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE
                | vk::DebugUtilsMessageTypeFlagsEXT::DEVICE_ADDRESS_BINDING,
        )
        .pfn_user_callback(Some(callback))
        .user_data(std::ptr::null_mut());
    let mut messenger = vk::DebugUtilsMessengerEXT::null();
    let result = unsafe { create(instance, &info, std::ptr::null(), &mut messenger) };
    (result == vk::Result::SUCCESS && !messenger.is_null()).then_some(messenger)
}

pub unsafe fn destroy_messenger(
    get_instance_proc_addr: crate::layer::ffi::GetInstanceProcAddr,
    instance: vk::Instance,
    messenger: vk::DebugUtilsMessengerEXT,
) {
    let Some(destroy) = (unsafe {
        crate::layer::ffi::instance_function_optional::<vk::PFN_vkDestroyDebugUtilsMessengerEXT>(
            get_instance_proc_addr,
            instance,
            c"vkDestroyDebugUtilsMessengerEXT",
        )
    }) else {
        return;
    };
    unsafe { destroy(instance, messenger, std::ptr::null()) };
}
