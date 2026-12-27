use std::hash::{Hash, Hasher};

use crate::binary::{Reader, Result, Writer};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StackFrame {
    pub module: String,
    pub offset: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CallStack {
    pub frames: Vec<StackFrame>,
}

#[derive(Clone, Copy)]
pub struct StackAddresses {
    len: u8,
    addresses: [usize; MAX_FRAMES],
}

impl StackAddresses {
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn as_slice(&self) -> &[usize] {
        &self.addresses[..self.len as usize]
    }
}

impl PartialEq for StackAddresses {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for StackAddresses {}

impl Hash for StackAddresses {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

pub const MAX_FRAMES: usize = 32;

fn internal_module(module: &str) -> bool {
    let lower = module.to_ascii_lowercase();
    let lower = lower.strip_prefix("lib").unwrap_or(&lower);
    [
        "godray_core",
        "godray_capture",
        "godray_direct3d",
        "godray_metal",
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

    pub fn capture_addresses(skip: usize) -> super::StackAddresses {
        let mut raw = [std::ptr::null_mut::<c_void>(); super::MAX_FRAMES];
        let count = unsafe {
            RtlCaptureStackBackTrace(
                skip as u32 + 1,
                super::MAX_FRAMES as u32,
                raw.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        } as usize;
        let mut addresses = [0usize; super::MAX_FRAMES];
        for (slot, address) in addresses.iter_mut().zip(raw[..count].iter()) {
            *slot = *address as usize;
        }
        super::StackAddresses {
            len: count as u8,
            addresses,
        }
    }

    pub fn resolve_addresses(addresses: &super::StackAddresses) -> Vec<(String, u64)> {
        let mut frames = Vec::with_capacity(addresses.as_slice().len());
        for address in addresses.as_slice() {
            let address = *address as *mut c_void;
            let mut module: HMODULE = std::ptr::null_mut();
            let resolved = unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                        | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                    address as *const u16,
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
            let offset = (address as usize).wrapping_sub(module as usize) as u64;
            frames.push((name, offset));
        }
        frames
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod platform {
    use std::ffi::{CStr, c_void};

    pub fn capture_addresses(skip: usize) -> super::StackAddresses {
        let mut raw = [std::ptr::null_mut::<c_void>(); super::MAX_FRAMES];
        let count = unsafe { libc::backtrace(raw.as_mut_ptr(), super::MAX_FRAMES as i32) };
        let mut addresses = [0usize; super::MAX_FRAMES];
        if count <= 0 {
            return super::StackAddresses { len: 0, addresses };
        }
        let count = count as usize;
        let mut len = 0usize;
        for address in &raw[skip.min(count)..count] {
            addresses[len] = *address as usize;
            len += 1;
        }
        super::StackAddresses {
            len: len as u8,
            addresses,
        }
    }

    pub fn resolve_addresses(addresses: &super::StackAddresses) -> Vec<(String, u64)> {
        let mut frames = Vec::with_capacity(addresses.as_slice().len());
        for address in addresses.as_slice() {
            let address = *address as *mut c_void;
            let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
            if unsafe { libc::dladdr(address, &mut info) } == 0 {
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
            let offset = (address as usize).wrapping_sub(info.dli_fbase as usize) as u64;
            frames.push((name, offset));
        }
        frames
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    pub fn capture_addresses(_skip: usize) -> super::StackAddresses {
        super::StackAddresses {
            len: 0,
            addresses: [0usize; super::MAX_FRAMES],
        }
    }

    pub fn resolve_addresses(_addresses: &super::StackAddresses) -> Vec<(String, u64)> {
        Vec::new()
    }
}

pub fn capture_addresses(skip: usize) -> StackAddresses {
    platform::capture_addresses(skip)
}

#[cfg(windows)]
pub fn pin_current_module() {
    use std::sync::Once;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
    };
    static PIN: Once = Once::new();
    PIN.call_once(|| {
        let mut module = std::ptr::null_mut();
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                pin_current_module as *const u16,
                &mut module,
            );
        }
    });
}

#[cfg(not(windows))]
pub fn pin_current_module() {}

pub fn resolve_addresses(addresses: &StackAddresses) -> CallStack {
    let mut frames = Vec::new();
    for (module, offset) in platform::resolve_addresses(addresses) {
        push_frame(&mut frames, &module, offset);
    }
    CallStack { frames }
}

pub fn capture(skip: usize) -> CallStack {
    resolve_addresses(&capture_addresses(skip))
}

impl CallStack {
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.frames.len())?;
        for frame in &self.frames {
            writer.string(&frame.module)?;
            writer.u64(frame.offset);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut frames = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            frames.push(StackFrame {
                module: reader.string()?,
                offset: reader.u64()?,
            });
        }
        Ok(Self { frames })
    }
}
