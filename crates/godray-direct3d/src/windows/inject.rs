use std::collections::BTreeSet;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
};
use windows::Win32::System::ProcessStatus::{
    EnumProcessModulesEx, GetModuleBaseNameW, LIST_MODULES_ALL,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateRemoteThread, GetCurrentProcessId, GetExitCodeThread, OpenProcess,
    OpenThread, PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE, ResumeThread, THREAD_QUERY_INFORMATION,
    THREAD_SUSPEND_RESUME, WaitForSingleObject,
};
use windows::core::{PCWSTR, w};

use crate::file::Error;

const ATTACH_EXPORT: &[u8] = b"godray_direct3d_attach";
const INFINITE_WAIT: u32 = 30_000;
const CHILD_WATCH_INTERVAL: Duration = Duration::from_millis(15);

fn executable_is_32bit(program: &std::ffi::OsStr) -> bool {
    let path = Path::new(program);
    let bytes = std::fs::read(path).or_else(|_| {
        if path.extension().is_none() {
            std::fs::read(path.with_extension("exe"))
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
        }
    });
    let Ok(bytes) = bytes else {
        return false;
    };
    let Some(offset) = read_u32(&bytes, 0x3c) else {
        return false;
    };
    let pe = offset as usize;
    bytes.get(pe..pe + 4) == Some(b"PE\0\0") && read_u16(&bytes, pe + 4) == Some(0x014c)
}

pub fn spawn_captured(command: &mut Command, library: &Path) -> Result<Child, Error> {
    if executable_is_32bit(command.get_program()) {
        return Err(Error::Windows(format!(
            "{} is a 32-bit executable; only 64-bit processes can be captured",
            Path::new(command.get_program()).display()
        )));
    }
    use std::os::windows::process::CommandExt;
    command.creation_flags(CREATE_SUSPENDED.0);
    let mut child = command.spawn()?;
    if let Err(error) = inject_and_resume(&child, library) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

fn inject_and_resume(child: &Child, library: &Path) -> Result<(), Error> {
    let process = child.id();
    let process_handle = process_handle(child);
    let primary = find_primary_thread(process)?;
    let result = (|| {
        inject_process(process_handle, process, library)?;
        let resumed = unsafe { ResumeThread(primary) };
        if resumed == u32::MAX {
            return Err(Error::Windows(
                "cannot resume the captured process".to_owned(),
            ));
        }
        Ok(())
    })();
    let _ = unsafe { CloseHandle(primary) };
    result
}

fn inject_process(process_handle: HANDLE, process: u32, library: &Path) -> Result<(), Error> {
    let library_wide = wide(library.as_os_str());
    let remote_library = remote_alloc(process_handle, library_wide.len() * 2)?;
    let cleanup = RemoteAllocation {
        process: process_handle,
        pointer: remote_library,
    };
    let write = unsafe {
        WriteProcessMemory(
            process_handle,
            remote_library.cast(),
            library_wide.as_ptr().cast(),
            library_wide.len() * 2,
            None,
        )
    };
    if let Err(error) = write {
        return Err(Error::Windows(format!(
            "cannot write the Direct3D 12 capture library path into process {process}: {error}"
        )));
    }
    let load_library = load_library_address()?;
    let loader = run_remote(process_handle, load_library, remote_library as usize)?;
    let _ = unsafe { CloseHandle(loader) };
    let module = find_module(process_handle, library)?;
    let rva = export_rva(library, ATTACH_EXPORT)?;
    let attach = run_remote(process_handle, module.wrapping_add(rva), 0)?;
    let mut attach_code = 0u32;
    let exit = unsafe { GetExitCodeThread(attach, &mut attach_code) };
    let _ = unsafe { CloseHandle(attach) };
    exit.map_err(|error| Error::Windows(format!("GetExitCodeThread failed: {error}")))?;
    if attach_code != 0 {
        return Err(Error::Windows(format!(
            "Direct3D 12 capture attachment failed in process {process}"
        )));
    }
    drop(cleanup);
    Ok(())
}

fn inject_running(process: u32, library: &Path) -> Result<(), Error> {
    let handle = unsafe {
        OpenProcess(
            PROCESS_CREATE_THREAD
                | PROCESS_VM_OPERATION
                | PROCESS_VM_WRITE
                | PROCESS_VM_READ
                | PROCESS_QUERY_INFORMATION,
            false,
            process,
        )
    }
    .map_err(|error| Error::Windows(format!("OpenProcess({process}) failed: {error}")))?;
    let result = inject_process(handle, process, library);
    let _ = unsafe { CloseHandle(handle) };
    result
}

fn current_module_path() -> Result<PathBuf, Error> {
    let mut module = HMODULE::default();
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(inject_process as *const u16),
            &mut module,
        )
    }
    .map_err(|error| Error::Windows(format!("GetModuleHandleExW failed: {error}")))?;
    let mut buffer = vec![0u16; 32768];
    let length = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
    if length == 0 {
        return Err(Error::Windows(
            "GetModuleFileNameW returned no capture library path".to_owned(),
        ));
    }
    buffer.truncate(length);
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buffer)))
}

pub(crate) fn spawn_child_watcher() {
    let Ok(library) = current_module_path() else {
        return;
    };
    let parent = unsafe { GetCurrentProcessId() };
    let _ = std::thread::Builder::new()
        .name("godray-child-capture".to_owned())
        .spawn(move || {
            let mut attempted = BTreeSet::new();
            loop {
                if let Ok(snapshot) = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
                    let mut entry = unsafe { std::mem::zeroed::<PROCESSENTRY32W>() };
                    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                    let mut okay = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
                    while okay {
                        let pid = entry.th32ProcessID;
                        if entry.th32ParentProcessID == parent
                            && pid != 0
                            && pid != parent
                            && attempted.insert(pid)
                        {
                            let _ = inject_running(pid, &library);
                        }
                        okay = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
                    }
                    let _ = unsafe { CloseHandle(snapshot) };
                }
                std::thread::sleep(CHILD_WATCH_INTERVAL);
            }
        });
}

struct RemoteAllocation {
    process: HANDLE,
    pointer: *mut u8,
}

impl Drop for RemoteAllocation {
    fn drop(&mut self) {
        let _ = unsafe { VirtualFreeEx(self.process, self.pointer.cast(), 0, MEM_RELEASE) };
    }
}

fn process_handle(child: &Child) -> HANDLE {
    use std::os::windows::io::AsRawHandle;
    HANDLE(child.as_raw_handle())
}

fn load_library_address() -> Result<usize, Error> {
    let kernel = unsafe { GetModuleHandleW(w!("kernel32.dll")) }
        .map_err(|error| Error::Windows(format!("GetModuleHandleW(kernel32) failed: {error}")))?;
    let address = unsafe { GetProcAddress(kernel, windows::core::s!("LoadLibraryW")) }
        .ok_or_else(|| Error::Windows("LoadLibraryW is missing from kernel32".to_owned()))?;
    Ok(address as usize)
}

fn run_remote(process: HANDLE, start: usize, parameter: usize) -> Result<HANDLE, Error> {
    let start_routine: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32 =
        unsafe { std::mem::transmute(start) };
    let thread = unsafe {
        CreateRemoteThread(
            process,
            None,
            0,
            Some(start_routine),
            Some(parameter as *const std::ffi::c_void),
            0,
            None,
        )
    }
    .map_err(|error| Error::Windows(format!("CreateRemoteThread failed: {error}")))?;
    let wait = unsafe { WaitForSingleObject(thread, INFINITE_WAIT) };
    if wait != WAIT_OBJECT_0 {
        let _ = unsafe { CloseHandle(thread) };
        return Err(Error::Windows(
            "the injected Direct3D 12 capture thread timed out".to_owned(),
        ));
    }
    Ok(thread)
}

fn remote_alloc(process: HANDLE, bytes: usize) -> Result<*mut u8, Error> {
    let pointer = unsafe {
        VirtualAllocEx(
            process,
            None,
            bytes,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    if pointer.is_null() {
        return Err(Error::Windows(
            "VirtualAllocEx failed in the captured process".to_owned(),
        ));
    }
    Ok(pointer.cast())
}

fn find_primary_thread(process: u32) -> Result<HANDLE, Error> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }
        .map_err(|error| Error::Windows(format!("thread snapshot failed: {error}")))?;
    let mut entry = unsafe { std::mem::zeroed::<THREADENTRY32>() };
    entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    let mut found = None;
    let mut okay = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    while okay {
        if entry.th32OwnerProcessID == process {
            found = Some(entry.th32ThreadID);
            break;
        }
        okay = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    let id = found.ok_or_else(|| {
        Error::Windows(format!(
            "process {process} has no thread to resume after injection"
        ))
    })?;
    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_QUERY_INFORMATION, false, id) }
        .map_err(|error| Error::Windows(format!("OpenThread({id}) failed: {error}")))?;
    Ok(thread)
}

fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    value.encode_wide().chain(std::iter::once(0)).collect()
}

fn find_module(process: HANDLE, library: &Path) -> Result<usize, Error> {
    let expected: Vec<u16> = library
        .file_name()
        .map(|name| {
            wide(name)
                .into_iter()
                .take_while(|character| *character != 0)
                .collect::<Vec<u16>>()
        })
        .ok_or_else(|| Error::Windows("capture library path has no file name".to_owned()))?;
    let mut modules = vec![HMODULE::default(); 256];
    loop {
        let mut needed = 0u32;
        let result = unsafe {
            EnumProcessModulesEx(
                process,
                modules.as_mut_ptr(),
                (modules.len() * size_of::<HMODULE>()) as u32,
                &mut needed,
                LIST_MODULES_ALL,
            )
        };
        result.map_err(|error| Error::Windows(format!("module enumeration failed: {error}")))?;
        let required = (needed as usize).div_ceil(size_of::<HMODULE>());
        if required <= modules.len() {
            modules.truncate(required);
            break;
        }
        modules.resize(required, HMODULE::default());
    }
    for module in modules {
        let mut name = vec![0u16; expected.len() + 2];
        let length = unsafe { GetModuleBaseNameW(process, Some(module), &mut name) } as usize;
        if length == expected.len()
            && ascii_lowercase(&name[..length]) == ascii_lowercase(&expected)
        {
            return Ok(module.0 as usize);
        }
    }
    Err(Error::Windows(
        "the injected Direct3D 12 library is missing from the process".to_owned(),
    ))
}

pub(super) fn ascii_lowercase(name: &[u16]) -> Vec<u16> {
    name.iter()
        .map(|character| {
            if (u16::from(b'A')..=u16::from(b'Z')).contains(character) {
                character + 32
            } else {
                *character
            }
        })
        .collect()
}

fn export_rva(path: &Path, name: &[u8]) -> Result<usize, Error> {
    let bytes = std::fs::read(path)?;
    let pe = read_u32(&bytes, 0x3c)
        .ok_or_else(|| Error::Windows("PE header offset is missing".to_owned()))?
        as usize;
    if bytes.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Err(Error::Windows(
            "capture library has no PE signature".to_owned(),
        ));
    }
    let section_count = read_u16(&bytes, pe + 6)
        .ok_or_else(|| Error::Windows("PE file header is truncated".to_owned()))?
        as usize;
    let optional_size = read_u16(&bytes, pe + 20)
        .ok_or_else(|| Error::Windows("PE file header is truncated".to_owned()))?
        as usize;
    let optional = pe + 24;
    let magic = read_u16(&bytes, optional)
        .ok_or_else(|| Error::Windows("PE optional header is truncated".to_owned()))?;
    let directory = optional
        + match magic {
            0x20b => 112,
            0x10b => 96,
            _ => {
                return Err(Error::Windows(
                    "capture library has no supported PE optional header".to_owned(),
                ));
            }
        };
    let export_rva = read_u32(&bytes, directory)
        .ok_or_else(|| Error::Windows("PE export directory is missing".to_owned()))?
        as usize;
    if export_rva == 0 {
        return Err(Error::Windows("capture library exports nothing".to_owned()));
    }
    let sections = optional + optional_size;
    let mut ranges = Vec::with_capacity(section_count);
    for index in 0..section_count {
        let header = sections + index * 40;
        let virtual_size = read_u32(&bytes, header + 8).unwrap_or(0) as usize;
        let virtual_address = read_u32(&bytes, header + 12).unwrap_or(0) as usize;
        let raw_size = read_u32(&bytes, header + 16).unwrap_or(0) as usize;
        let raw_pointer = read_u32(&bytes, header + 20).unwrap_or(0) as usize;
        ranges.push((virtual_address, virtual_size.max(raw_size), raw_pointer));
    }
    let offset = |rva: usize| -> Option<usize> {
        ranges
            .iter()
            .find_map(|(virtual_address, size, raw_pointer)| {
                (rva >= *virtual_address && rva < virtual_address + size)
                    .then_some(raw_pointer + rva - virtual_address)
            })
    };
    let export = offset(export_rva)
        .ok_or_else(|| Error::Windows("PE export directory escapes its sections".to_owned()))?;
    let name_count = read_u32(&bytes, export + 24)
        .ok_or_else(|| Error::Windows("PE export table is truncated".to_owned()))?
        as usize;
    let function_table = read_u32(&bytes, export + 28)
        .ok_or_else(|| Error::Windows("PE export table is truncated".to_owned()))?
        as usize;
    let name_table = read_u32(&bytes, export + 32)
        .ok_or_else(|| Error::Windows("PE export table is truncated".to_owned()))?
        as usize;
    let ordinal_table = read_u32(&bytes, export + 36)
        .ok_or_else(|| Error::Windows("PE export table is truncated".to_owned()))?
        as usize;
    for index in 0..name_count {
        let name_rva = read_u32(
            &bytes,
            offset(name_table).ok_or_else(|| {
                Error::Windows("PE export name table escapes its sections".to_owned())
            })? + index * 4,
        )
        .ok_or_else(|| Error::Windows("PE export name table is truncated".to_owned()))?
            as usize;
        let start = offset(name_rva)
            .ok_or_else(|| Error::Windows("PE export name escapes its sections".to_owned()))?;
        let tail = bytes
            .get(start..)
            .ok_or_else(|| Error::Windows("PE export name escapes the file".to_owned()))?;
        let end = tail
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(tail.len());
        if &tail[..end] == name {
            let ordinal = read_u16(
                &bytes,
                offset(ordinal_table).ok_or_else(|| {
                    Error::Windows("PE export ordinal table escapes its sections".to_owned())
                })? + index * 2,
            )
            .ok_or_else(|| Error::Windows("PE export ordinal table is truncated".to_owned()))?
                as usize;
            let function = read_u32(
                &bytes,
                offset(function_table).ok_or_else(|| {
                    Error::Windows("PE export function table escapes its sections".to_owned())
                })? + ordinal * 4,
            )
            .ok_or_else(|| Error::Windows("PE export function table is truncated".to_owned()))?;
            return Ok(function as usize);
        }
    }
    Err(Error::Windows(format!(
        "capture library does not export {}",
        String::from_utf8_lossy(name)
    )))
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}
