use ash::vk;
use lampas_model::vulkan::{ExternalHandle, ExternalHandleKind};

use crate::error::Error;

#[derive(Clone, Copy, Default)]
pub struct Api {
    win32: Option<vk::PFN_vkGetMemoryWin32HandleKHR>,
    fd: Option<vk::PFN_vkGetMemoryFdKHR>,
}

impl Api {
    pub fn load(instance: &ash::Instance, device: &ash::Device) -> Self {
        Self {
            win32: load(instance, device, c"vkGetMemoryWin32HandleKHR"),
            fd: load(instance, device, c"vkGetMemoryFdKHR"),
        }
    }

    pub fn supports(&self, kind: ExternalHandleKind) -> bool {
        match kind {
            ExternalHandleKind::Win32 => self.win32.is_some(),
            ExternalHandleKind::Fd => self.fd.is_some(),
            ExternalHandleKind::HostPointer => true,
            ExternalHandleKind::AndroidHardwareBuffer => false,
        }
    }
}

fn load<T>(instance: &ash::Instance, device: &ash::Device, name: &std::ffi::CStr) -> Option<T> {
    let pointer = unsafe { instance.get_device_proc_addr(device.handle(), name.as_ptr()) }?;
    Some(unsafe { std::mem::transmute_copy::<vk::PFN_vkVoidFunction, T>(&Some(pointer)) })
}

pub enum OwnedHandle {
    Win32(isize),
    Fd(std::ffi::c_int),
}

impl OwnedHandle {
    pub const fn raw(&self) -> u64 {
        match self {
            Self::Win32(handle) => *handle as usize as u64,
            Self::Fd(fd) => *fd as u64,
        }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        match *self {
            Self::Win32(handle) => {
                #[cfg(windows)]
                unsafe {
                    close_handle(handle);
                }
                #[cfg(not(windows))]
                let _ = handle;
            }
            Self::Fd(fd) => {
                #[cfg(unix)]
                unsafe {
                    close_fd(fd);
                }
                #[cfg(not(unix))]
                let _ = fd;
            }
        }
    }
}

pub fn export(
    api: &Api,
    device: &ash::Device,
    memory: vk::DeviceMemory,
    handle: ExternalHandle,
) -> Result<OwnedHandle, Error> {
    match handle.kind {
        ExternalHandleKind::Win32 => {
            let get = api
                .win32
                .ok_or(Error::MissingExtension("VK_KHR_external_memory_win32"))?;
            let info = vk::MemoryGetWin32HandleInfoKHR::default()
                .memory(memory)
                .handle_type(vk::ExternalMemoryHandleTypeFlags::from_raw(
                    handle.handle_type,
                ));
            let mut value: vk::HANDLE = 0;
            let result = unsafe { get(device.handle(), &info, &mut value) };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkGetMemoryWin32HandleKHR",
                    source: result,
                });
            }
            if value == 0 {
                return Err(Error::UnsupportedCapture(format!(
                    "replay exported memory {memory:?} but the device returned a zero Win32 handle"
                )));
            }
            Ok(OwnedHandle::Win32(value))
        }
        ExternalHandleKind::Fd => {
            let get = api
                .fd
                .ok_or(Error::MissingExtension("VK_KHR_external_memory_fd"))?;
            let info = vk::MemoryGetFdInfoKHR::default()
                .memory(memory)
                .handle_type(vk::ExternalMemoryHandleTypeFlags::from_raw(
                    handle.handle_type,
                ));
            let mut value: std::ffi::c_int = -1;
            let result = unsafe { get(device.handle(), &info, &mut value) };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkGetMemoryFdKHR",
                    source: result,
                });
            }
            if value < 0 {
                return Err(Error::UnsupportedCapture(format!(
                    "replay exported memory {memory:?} but the device returned a negative file descriptor"
                )));
            }
            Ok(OwnedHandle::Fd(value))
        }
        ExternalHandleKind::HostPointer => Err(Error::UnsupportedCapture(format!(
            "memory {memory:?} names a host pointer import, which has no exported handle to recreate"
        ))),
        ExternalHandleKind::AndroidHardwareBuffer => Err(Error::UnsupportedCapture(format!(
            "memory {memory:?} names an Android hardware buffer import, which cannot be exported as a shared handle"
        ))),
    }
}

#[derive(Debug)]
pub struct HostAllocation {
    storage: Box<[u8]>,
    offset: usize,
    size: usize,
}

impl HostAllocation {
    pub fn new(size: u64, alignment: u64) -> Result<Self, Error> {
        let alignment = usize::try_from(alignment.max(1)).map_err(|_| {
            Error::UnsupportedCapture(format!(
                "host pointer alignment {alignment} does not fit this host"
            ))
        })?;
        let size = usize::try_from(size.max(1)).map_err(|_| {
            Error::UnsupportedCapture(format!(
                "host pointer import size {size} does not fit this host"
            ))
        })?;
        let total = size.checked_add(alignment - 1).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "host pointer import size {size} plus alignment {alignment} overflows this host"
            ))
        })?;
        let storage = vec![0u8; total].into_boxed_slice();
        let base = storage.as_ptr() as usize;
        let aligned = base.checked_next_multiple_of(alignment).ok_or_else(|| {
            Error::UnsupportedCapture(
                "host pointer alignment overflows the host address space".to_owned(),
            )
        })?;
        Ok(Self {
            offset: aligned - base,
            storage,
            size,
        })
    }

    pub fn pointer(&self) -> *mut u8 {
        self.storage.as_ptr().wrapping_add(self.offset) as *mut u8
    }

    pub const fn size(&self) -> usize {
        self.size
    }
}

#[derive(Clone, Copy)]
pub enum Allocation {
    Export {
        handle_types: u32,
    },
    Import {
        kind: ExternalHandleKind,
        handle_type: u32,
        handle: u64,
    },
    Host {
        handle_type: u32,
        pointer: usize,
    },
}

#[cfg(windows)]
unsafe extern "system" {
    fn CloseHandle(handle: isize) -> i32;
}

#[cfg(windows)]
unsafe fn close_handle(handle: isize) {
    if handle != 0 {
        unsafe {
            CloseHandle(handle);
        }
    }
}

#[cfg(unix)]
unsafe extern "C" {
    fn close(fd: std::ffi::c_int) -> std::ffi::c_int;
}

#[cfg(unix)]
unsafe fn close_fd(fd: std::ffi::c_int) {
    if fd >= 0 {
        unsafe {
            close(fd);
        }
    }
}
