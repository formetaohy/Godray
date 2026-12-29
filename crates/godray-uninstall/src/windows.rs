use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE,
    LPARAM,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    OPEN_EXISTING, SYNCHRONIZE,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
    RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, INFINITE, OpenProcess, PROCESS_INFORMATION, STARTUPINFOW,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};

use crate::{
    Error, Options, confirm, external_state_file, plan_header, remove_state_file, success_line,
};

struct Plan {
    install_dir: PathBuf,
    state_file: Option<PathBuf>,
    user_path: Option<(u32, Vec<u16>)>,
}

impl Plan {
    fn describe(&self) -> Vec<String> {
        let mut actions = Vec::new();
        if let Some(path) = &self.state_file {
            actions.push(format!("remove {}", path.display()));
        }
        if self.user_path.is_some() {
            actions.push(format!("remove PATH entry {}", self.install_dir.display()));
        }
        actions.push(format!("remove {}", self.install_dir.display()));
        actions
    }
}

pub(crate) fn run(install_dir: &Path, options: Options) -> Result<String, Error> {
    let plan = build_plan(install_dir)?;
    if options.dry_run {
        let mut output = plan_header(install_dir);
        for action in plan.describe() {
            output.push_str(&action);
            output.push('\n');
        }
        return Ok(output);
    }
    if !options.yes && !confirm(install_dir)? {
        return Ok("uninstall cancelled\n".to_owned());
    }
    if let Some(path) = &plan.state_file {
        remove_state_file(path)?;
    }
    if let Some((kind, value)) = &plan.user_path {
        write_user_path(*kind, value)?;
    }
    schedule_cleanup(install_dir)?;
    Ok(success_line(install_dir))
}

fn build_plan(install_dir: &Path) -> Result<Plan, Error> {
    let state_file = external_state_file(install_dir);
    let user_path = match read_user_path()? {
        Some((kind, value)) => filter_path_entries(&value, install_dir).map(|rest| (kind, rest)),
        None => None,
    };
    Ok(Plan {
        install_dir: install_dir.to_path_buf(),
        state_file,
        user_path,
    })
}

fn filter_path_entries(value: &[u16], install_dir: &Path) -> Option<Vec<u16>> {
    let target = install_dir
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_owned();
    let mut changed = false;
    let mut output: Vec<u16> = Vec::new();
    for entry in value.split(|unit| *unit == b';' as u16) {
        if entry.is_empty() {
            continue;
        }
        let text = String::from_utf16_lossy(entry);
        let normalized = text.trim().trim_matches('"').trim_end_matches(['\\', '/']);
        if normalized.eq_ignore_ascii_case(&target) {
            changed = true;
            continue;
        }
        if !output.is_empty() {
            output.push(b';' as u16);
        }
        output.extend_from_slice(entry);
    }
    changed.then_some(output)
}

struct RegistryKey(HKEY);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn open_environment(access: u32) -> Result<RegistryKey, Error> {
    let name = wide("Environment");
    let mut key = ptr::null_mut();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, name.as_ptr(), 0, access, &mut key) };
    if status != ERROR_SUCCESS {
        return Err(registry_error("open HKCU\\Environment", status));
    }
    Ok(RegistryKey(key))
}

fn read_user_path() -> Result<Option<(u32, Vec<u16>)>, Error> {
    let key = open_environment(KEY_QUERY_VALUE)?;
    let name = wide("Path");
    let mut kind = 0u32;
    let mut length = 0u32;
    let mut status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            ptr::null_mut(),
            &mut length,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(registry_error("query user PATH", status));
    }
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return Err(Error::Registry(format!(
            "user PATH has unsupported registry type {kind}"
        )));
    }
    let mut bytes = vec![0u8; length as usize];
    if !bytes.is_empty() {
        status = unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                ptr::null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut length,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(registry_error("query user PATH", status));
        }
        bytes.truncate(length as usize);
    }
    let mut units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    if units.last() == Some(&0) {
        units.pop();
    }
    Ok(Some((kind, units)))
}

fn write_user_path(kind: u32, value: &[u16]) -> Result<(), Error> {
    let key = open_environment(KEY_SET_VALUE)?;
    let name = wide("Path");
    let status = if value.is_empty() {
        unsafe { RegDeleteValueW(key.0, name.as_ptr()) }
    } else {
        let mut units = value.to_vec();
        units.push(0);
        let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        unsafe {
            RegSetValueExW(
                key.0,
                name.as_ptr(),
                0,
                kind,
                bytes.as_ptr(),
                u32::try_from(bytes.len()).expect("user PATH must fit in a registry value"),
            )
        }
    };
    if status != ERROR_SUCCESS {
        return Err(registry_error("write user PATH", status));
    }
    let environment = wide("Environment");
    let _ = unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            environment.as_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            5000,
            ptr::null_mut(),
        )
    };
    Ok(())
}

fn registry_error(operation: &str, status: u32) -> Error {
    Error::Registry(format!(
        "cannot {operation}: {}",
        io::Error::from_raw_os_error(status as i32)
    ))
}

fn schedule_cleanup(install_dir: &Path) -> Result<(), Error> {
    let executable = std::env::current_exe()?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let helper = std::env::temp_dir().join(format!(
        "godray-uninstall-{}-{stamp}.exe",
        std::process::id()
    ));
    if let Err(error) = fs::copy(&executable, &helper) {
        let _ = fs::remove_file(&helper);
        return Err(error.into());
    }
    let helper_name = wide_os(helper.as_os_str());
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    let handle = unsafe {
        CreateFileW(
            helper_name.as_ptr(),
            GENERIC_READ | DELETE,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            &attributes,
            OPEN_EXISTING,
            FILE_FLAG_DELETE_ON_CLOSE,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        let _ = fs::remove_file(&helper);
        return Err(error.into());
    }
    let guard = HandleGuard(handle);
    let result = spawn_inherited(
        &helper,
        &[
            OsString::from("uninstall-cleanup"),
            OsString::from("--directory"),
            install_dir.as_os_str().to_os_string(),
            OsString::from("--parent"),
            OsString::from(std::process::id().to_string()),
        ],
    );
    drop(guard);
    if result.is_err() {
        let _ = fs::remove_file(&helper);
    }
    result
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub(crate) fn cleanup(directory: &Path, parent: u32) -> Result<(), Error> {
    wait_for_process(parent);
    let mut failure = None;
    for _ in 0..50 {
        match fs::remove_dir_all(directory) {
            Ok(()) => {
                failure = None;
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                failure = None;
                break;
            }
            Err(error) => {
                failure = Some(error);
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| OsString::from("cmd.exe"));
    let self_delete = spawn_inherited(
        Path::new(&comspec),
        &[
            OsString::from("/D"),
            OsString::from("/C"),
            OsString::from("exit"),
        ],
    );
    if let Some(error) = failure {
        return Err(error.into());
    }
    self_delete
}

fn wait_for_process(pid: u32) {
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return;
    }
    unsafe {
        WaitForSingleObject(handle, INFINITE);
        CloseHandle(handle);
    }
}

fn spawn_inherited(executable: &Path, arguments: &[OsString]) -> Result<(), Error> {
    let application = wide_os(executable.as_os_str());
    let mut command = quote_argument(executable.as_os_str());
    for argument in arguments {
        command.push(' ');
        command.push_str(&quote_argument(argument.as_os_str()));
    }
    let mut command_line: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
    let mut startup: STARTUPINFOW = unsafe { zeroed() };
    startup.cb = size_of::<STARTUPINFOW>() as u32;
    let mut process: PROCESS_INFORMATION = unsafe { zeroed() };
    let current_directory = wide_os(std::env::temp_dir().as_os_str());
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            CREATE_NO_WINDOW,
            ptr::null(),
            current_directory.as_ptr(),
            &startup,
            &mut process,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error().into());
    }
    unsafe {
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(())
}

fn quote_argument(argument: &OsStr) -> String {
    let text = argument.to_string_lossy();
    let needs_quotes = text.is_empty()
        || text
            .chars()
            .any(|character| character == ' ' || character == '\t' || character == '"');
    if !needs_quotes {
        return text.into_owned();
    }
    let mut quoted = String::from("\"");
    let mut backslashes = 0usize;
    for character in text.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..=backslashes {
                    quoted.push('\\');
                }
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    quoted.push('\\');
                }
                backslashes = 0;
                quoted.push(character);
            }
        }
    }
    for _ in 0..backslashes * 2 {
        quoted.push('\\');
    }
    quoted.push('"');
    quoted
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_os(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}
