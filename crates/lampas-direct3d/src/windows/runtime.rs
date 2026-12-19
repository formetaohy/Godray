use std::collections::BTreeSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use lampas_model::direct3d::RuntimeInfo;
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryW,
};
use windows::core::{GUID, HRESULT, PCWSTR, s, w};

pub const RUNTIME_ENV: &str = "LAMPAS_D3D12_RUNTIME";

type GetInterfaceFunction =
    unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

struct SelectedCore {
    directory: String,
    get_interface: GetInterfaceFunction,
}

static SELECTED_CORE: Mutex<Option<SelectedCore>> = Mutex::new(None);

pub fn activate(selected: &SelectedRuntime) -> Result<(), String> {
    let mut guard = SELECTED_CORE
        .lock()
        .map_err(|_| "selected Direct3D 12 runtime lock is poisoned".to_owned())?;
    if guard
        .as_ref()
        .is_some_and(|core| core.directory.eq_ignore_ascii_case(&selected.directory))
    {
        return Ok(());
    }
    let path = PathBuf::from(&selected.directory).join("D3D12Core.dll");
    let wide = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<u16>>();
    let module = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }
        .map_err(|error| format!("loading Direct3D 12 runtime {}: {error}", path.display()))?;
    let function = unsafe { GetProcAddress(module, s!("D3D12GetInterface")) }.ok_or_else(|| {
        format!(
            "Direct3D 12 runtime {} does not export D3D12GetInterface",
            path.display()
        )
    })?;
    let get_interface: GetInterfaceFunction = unsafe { std::mem::transmute(function) };
    *guard = Some(SelectedCore {
        directory: selected.directory.clone(),
        get_interface,
    });
    Ok(())
}

pub(crate) fn selected_get_interface() -> Option<GetInterfaceFunction> {
    SELECTED_CORE
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|core| core.get_interface))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedRuntime {
    pub sdk_version: u32,
    pub directory: String,
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, String> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| "file offset overflow".to_owned())?;
    let bytes = data
        .get(offset..end)
        .ok_or_else(|| "truncated Direct3D 12 runtime".to_owned())?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| "file offset overflow".to_owned())?;
    let bytes = data
        .get(offset..end)
        .ok_or_else(|| "truncated Direct3D 12 runtime".to_owned())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn rva_to_offset(sections: &[(u32, u32, u32, u32)], rva: u32) -> Option<usize> {
    for &(virtual_address, virtual_size, raw_pointer, raw_size) in sections {
        let mapped = u64::from(virtual_address);
        let span = u64::from(virtual_size.max(raw_size));
        let offset = u64::from(rva);
        if offset >= mapped && offset < mapped + span {
            let delta = offset - mapped;
            if delta < u64::from(raw_size) {
                return usize::try_from(u64::from(raw_pointer) + delta).ok();
            }
        }
    }
    None
}

pub fn library_sdk_version(path: &Path) -> Result<u32, String> {
    let data =
        std::fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if data.get(0..2) != Some(b"MZ") {
        return Err(format!("{} is not a Windows module", path.display()));
    }
    let pe_offset = read_u32(&data, 0x3c)? as usize;
    if data.get(pe_offset..pe_offset + 4) != Some(b"PE\0\0") {
        return Err(format!("{} is not a PE module", path.display()));
    }
    let coff = pe_offset + 4;
    let section_count = usize::from(read_u16(&data, coff + 2)?);
    let optional_size = usize::from(read_u16(&data, coff + 16)?);
    let optional = coff + 20;
    let magic = read_u16(&data, optional)?;
    let directory_offset = match magic {
        0x20b => 112,
        0x10b => 96,
        other => {
            return Err(format!(
                "{} has unknown PE magic 0x{other:04x}",
                path.display()
            ));
        }
    };
    let export_rva = read_u32(&data, optional + directory_offset)?;
    if export_rva == 0 {
        return Err(format!("{} has no export directory", path.display()));
    }
    let section_table = optional + optional_size;
    let mut sections = Vec::with_capacity(section_count);
    for index in 0..section_count {
        let entry = section_table + index * 40;
        let virtual_size = read_u32(&data, entry + 8)?;
        let virtual_address = read_u32(&data, entry + 12)?;
        let raw_size = read_u32(&data, entry + 16)?;
        let raw_pointer = read_u32(&data, entry + 20)?;
        sections.push((virtual_address, virtual_size, raw_pointer, raw_size));
    }
    let export = rva_to_offset(&sections, export_rva)
        .ok_or_else(|| format!("{} export directory is unmapped", path.display()))?;
    let function_count = read_u32(&data, export + 20)?;
    let name_count = read_u32(&data, export + 24)?;
    let functions_rva = read_u32(&data, export + 28)?;
    let names_rva = read_u32(&data, export + 32)?;
    let ordinals_rva = read_u32(&data, export + 36)?;
    let functions = rva_to_offset(&sections, functions_rva)
        .ok_or_else(|| format!("{} export functions are unmapped", path.display()))?;
    let names = rva_to_offset(&sections, names_rva)
        .ok_or_else(|| format!("{} export names are unmapped", path.display()))?;
    let ordinals = rva_to_offset(&sections, ordinals_rva)
        .ok_or_else(|| format!("{} export ordinals are unmapped", path.display()))?;
    for index in 0..name_count as usize {
        let name_rva = read_u32(&data, names + index * 4)?;
        let name_offset = rva_to_offset(&sections, name_rva)
            .ok_or_else(|| format!("{} export name is unmapped", path.display()))?;
        let tail = data
            .get(name_offset..)
            .ok_or_else(|| "truncated Direct3D 12 runtime".to_owned())?;
        let length = tail
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| "unterminated Direct3D 12 runtime export name".to_owned())?;
        if &tail[..length] != b"D3D12SDKVersion" {
            continue;
        }
        let ordinal = usize::from(read_u16(&data, ordinals + index * 2)?);
        if ordinal >= function_count as usize {
            return Err(format!("{} export ordinal is invalid", path.display()));
        }
        let function_rva = read_u32(&data, functions + ordinal * 4)?;
        let value_offset = rva_to_offset(&sections, function_rva)
            .ok_or_else(|| format!("{} D3D12SDKVersion is unmapped", path.display()))?;
        return read_u32(&data, value_offset);
    }
    Err(format!(
        "{} does not export D3D12SDKVersion",
        path.display()
    ))
}

pub fn current_runtime() -> Option<RuntimeInfo> {
    let module = unsafe { GetModuleHandleW(w!("D3D12Core.dll")) }.ok()?;
    let mut buffer = [0u16; 32768];
    let length = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    let library_path = PathBuf::from(String::from_utf16_lossy(&buffer[..length]));
    let sdk_version = unsafe {
        GetProcAddress(module, s!("D3D12SDKVersion")).map(|entry| *(entry as usize as *const u32))
    }
    .or_else(|| library_sdk_version(&library_path).ok())?;
    Some(RuntimeInfo {
        sdk_version,
        library_path: library_path.to_string_lossy().into_owned(),
    })
}

fn system_library_path() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    let path = PathBuf::from(root).join("System32").join("D3D12Core.dll");
    path.is_file().then_some(path)
}

pub fn system_runtime_version() -> u32 {
    static VERSION: OnceLock<u32> = OnceLock::new();
    *VERSION.get_or_init(|| {
        system_library_path()
            .and_then(|path| library_sdk_version(&path).ok())
            .unwrap_or(0)
    })
}

fn runtime_candidates(
    configured: Option<&Path>,
    captured_library: Option<&str>,
    captured_executable: Option<&str>,
) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut candidates = Vec::new();
    let mut push = |path: PathBuf| {
        let key = path.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            candidates.push(path);
        }
    };
    if let Some(configured) = std::env::var_os(RUNTIME_ENV) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            push(path);
        } else {
            push(path.join("D3D12Core.dll"));
        }
    }
    if let Some(path) = configured {
        push(path.to_path_buf());
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        push(directory.join("D3D12").join("D3D12Core.dll"));
        push(directory.join("D3D12Core.dll"));
    }
    if let Some(library) = captured_library
        && !library.is_empty()
    {
        push(PathBuf::from(library));
        let path = Path::new(library);
        if let Some(directory) = path.parent() {
            let parent = directory.parent().unwrap_or(directory);
            push(parent.join("D3D12").join("D3D12Core.dll"));
        }
    }
    if let Some(executable) = captured_executable
        && !executable.is_empty()
        && let Some(directory) = Path::new(executable).parent()
    {
        push(directory.join("D3D12").join("D3D12Core.dll"));
    }
    candidates
}

fn directory_with_separator(path: &Path) -> String {
    let mut text = path.to_string_lossy().into_owned();
    if !text.ends_with('\\') && !text.ends_with('/') {
        text.push('\\');
    }
    text
}

pub fn select(
    capture: Option<&RuntimeInfo>,
    captured_executable: Option<&str>,
) -> Result<Option<SelectedRuntime>, String> {
    let required = capture.map_or(0, |runtime| runtime.sdk_version);
    let system = system_runtime_version();
    if required <= system {
        return Ok(None);
    }
    let configured = lampas_environment::configured_path(lampas_environment::Component::D3d12)
        .map_err(|error| error.to_string())?;
    let candidates = runtime_candidates(
        configured.as_deref(),
        capture.map(|runtime| runtime.library_path.as_str()),
        captured_executable,
    );
    for candidate in &candidates {
        if !candidate.is_file() {
            continue;
        }
        let Ok(version) = library_sdk_version(candidate) else {
            continue;
        };
        if version < required {
            continue;
        }
        let directory = candidate
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        return Ok(Some(SelectedRuntime {
            sdk_version: version,
            directory: directory_with_separator(&directory),
        }));
    }
    let searched = candidates
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "Direct3D 12 capture requires runtime SDK version {required} (D3D12Core.dll), but the system runtime is version {system} and no compatible runtime was found in: {searched}; place a compatible D3D12Core.dll in a D3D12 folder beside lampas, run lampas init or set {RUNTIME_ENV}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rva_mapping_respects_section_raw_bounds() {
        let sections = [(0x1000, 0x2000, 0x400, 0x1800)];
        assert_eq!(rva_to_offset(&sections, 0x1000), Some(0x400));
        assert_eq!(rva_to_offset(&sections, 0x27ff), Some(0x1bff));
        assert_eq!(rva_to_offset(&sections, 0x2800), None);
        assert_eq!(rva_to_offset(&sections, 0x0fff), None);
    }

    #[test]
    fn truncated_module_is_rejected() {
        assert!(library_sdk_version(Path::new("NUL")).is_err());
    }

    #[test]
    fn installed_runtime_directory_uses_expected_name() {
        let candidates = runtime_candidates(None, None, None);
        let directory = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("D3D12")
            .join("D3D12Core.dll");
        assert!(candidates.contains(&directory));
    }

    #[test]
    fn configured_runtime_is_searched_before_executable_directory() {
        let configured = PathBuf::from("runtime").join("D3D12Core.dll");
        let candidates = runtime_candidates(Some(&configured), None, None);
        assert_eq!(candidates.first(), Some(&configured));
    }

    #[test]
    fn selected_runtime_directory_keeps_trailing_separator() {
        assert_eq!(directory_with_separator(Path::new("runtime")), "runtime\\");
        assert_eq!(
            directory_with_separator(Path::new("runtime\\")),
            "runtime\\"
        );
    }
}
