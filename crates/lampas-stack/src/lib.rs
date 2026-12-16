use lampas_core::{CallStack, StackFrame};

pub const MAX_FRAMES: usize = 32;

fn internal_module(module: &str) -> bool {
    let lower = module.to_ascii_lowercase();
    let lower = lower.strip_prefix("lib").unwrap_or(&lower);
    [
        "lampas_stack",
        "lampas_capture",
        "lampas_direct3d",
        "lampas_metal",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

fn push_frame(frames: &mut Vec<StackFrame>, module: &str, offset: u64) {
    if module.is_empty() || internal_module(module) {
        return;
    }
    frames.push(StackFrame {
        module: module.to_owned(),
        offset,
    });
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    pub fn capture(skip: usize) -> Vec<(String, u64)> {
        let mut raw = [std::ptr::null_mut::<c_void>(); super::MAX_FRAMES];
        let count = unsafe {
            RtlCaptureStackBackTrace(
                skip as u32 + 1,
                super::MAX_FRAMES as u32,
                raw.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        } as usize;
        let mut frames = Vec::with_capacity(count);
        for address in &raw[..count] {
            let mut module: HMODULE = std::ptr::null_mut();
            let resolved = unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                        | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                    *address as *const u16,
                    &mut module,
                )
            };
            if resolved == 0 || module.is_null() {
                continue;
            }
            let mut buffer = [0u16; 1024];
            let length =
                unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) };
            if length == 0 || length as usize >= buffer.len() {
                continue;
            }
            let path = String::from_utf16_lossy(&buffer[..length as usize]);
            let name = path
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or(path.as_str())
                .to_owned();
            let offset = (*address as usize).wrapping_sub(module as usize) as u64;
            frames.push((name, offset));
        }
        frames
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod platform {
    use std::ffi::{CStr, c_void};

    pub fn capture(skip: usize) -> Vec<(String, u64)> {
        let mut raw = [std::ptr::null_mut::<c_void>(); super::MAX_FRAMES];
        let count = unsafe { libc::backtrace(raw.as_mut_ptr(), super::MAX_FRAMES as i32) };
        if count <= 0 {
            return Vec::new();
        }
        let count = count as usize;
        let mut frames = Vec::with_capacity(count);
        for address in &raw[skip.min(count)..count] {
            let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
            if unsafe { libc::dladdr(*address, &mut info) } == 0 {
                continue;
            }
            if info.dli_fbase.is_null() || info.dli_fname.is_null() {
                continue;
            }
            let path = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy();
            let name = path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(path.as_ref())
                .to_owned();
            let offset = (*address as usize).wrapping_sub(info.dli_fbase as usize) as u64;
            frames.push((name, offset));
        }
        frames
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    pub fn capture(_skip: usize) -> Vec<(String, u64)> {
        Vec::new()
    }
}

pub fn capture(skip: usize) -> CallStack {
    let mut frames = Vec::new();
    for (module, offset) in platform::capture(skip) {
        push_frame(&mut frames, &module, offset);
    }
    CallStack { frames }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_records_path_independent_module_offsets() {
        let stack = capture(0);
        assert!(!stack.frames.is_empty());
        for frame in &stack.frames {
            assert!(!frame.module.is_empty());
            assert!(!frame.module.contains('/'), "{}", frame.module);
            assert!(!frame.module.contains('\\'), "{}", frame.module);
            let lower = frame.module.to_ascii_lowercase();
            assert!(!lower.contains("lampas_stack"), "{}", frame.module);
        }
        assert!(stack.frames.iter().any(|frame| frame.offset != 0));
    }
}
