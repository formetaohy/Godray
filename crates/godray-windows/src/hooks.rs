use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress, LoadLibraryW,
};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE,
    PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualProtect, VirtualQuery,
};
use windows::Win32::System::ProcessStatus::{
    EnumProcessModulesEx, GetModuleBaseNameW, LIST_MODULES_ALL,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{PCSTR, PCWSTR};

#[derive(Clone, Copy)]
pub struct ExportHook {
    pub library: &'static str,
    pub name: &'static [u8],
    pub replacement: usize,
    pub original: &'static AtomicUsize,
}

static HOOKS: Mutex<Vec<ExportHook>> = Mutex::new(Vec::new());

pub fn register(hook: ExportHook) {
    let mut hooks = HOOKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(existing) = hooks
        .iter_mut()
        .find(|existing| existing.library == hook.library && existing.name == hook.name)
    {
        *existing = hook;
        return;
    }
    hooks.push(hook);
}

pub fn install() -> Result<(), String> {
    let hooks = HOOKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if hooks.is_empty() {
        return Ok(());
    }
    unsafe { install_iat(&hooks) }?;
    unsafe { install_exports(&hooks) }
}

fn library_matches(hook: &ExportHook, module: &[u8]) -> bool {
    hook.library.as_bytes().eq_ignore_ascii_case(module)
}

unsafe fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn module_handle(library: &str) -> Result<(*mut c_void, usize), String> {
    let wide_name = unsafe { wide(library) };
    let module = match unsafe { GetModuleHandleW(PCWSTR(wide_name.as_ptr())) } {
        Ok(module) => module,
        Err(_) => unsafe { LoadLibraryW(PCWSTR(wide_name.as_ptr())) }
            .map_err(|error| format!("LoadLibraryW({library}) failed: {error}"))?,
    };
    let base = module.0 as usize;
    let image_size = unsafe { pe_image_size(base)? };
    Ok((module.0, image_size))
}

unsafe fn read_u16(pointer: *const u8) -> u16 {
    let mut bytes = [0u8; 2];
    unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), 2) };
    u16::from_le_bytes(bytes)
}

unsafe fn read_u32(pointer: *const u8) -> u32 {
    let mut bytes = [0u8; 4];
    unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), 4) };
    u32::from_le_bytes(bytes)
}

unsafe fn pe_optional(base: usize) -> Result<(usize, u16, usize), String> {
    let pe_offset = unsafe { read_u32((base + 0x3c) as *const u8) } as usize;
    if unsafe { std::slice::from_raw_parts((base + pe_offset) as *const u8, 4) } != b"PE\0\0" {
        return Err("module has no PE signature".to_owned());
    }
    let optional = base + pe_offset + 24;
    let magic = unsafe { read_u16(optional as *const u8) };
    let directory = match magic {
        0x20b => 112,
        0x10b => 96,
        _ => return Err("module has no supported PE optional header".to_owned()),
    };
    Ok((optional, magic, directory))
}

unsafe fn pe_image_size(base: usize) -> Result<usize, String> {
    let (optional, _, _) = unsafe { pe_optional(base)? };
    Ok(unsafe { read_u32((optional + 56) as *const u8) } as usize)
}

unsafe fn export_section(base: usize) -> Result<(usize, usize, usize), String> {
    let (optional, _, directory) = unsafe { pe_optional(base)? };
    let export_rva = unsafe { read_u32((optional + directory) as *const u8) } as usize;
    let export_size = unsafe { read_u32((optional + directory + 4) as *const u8) } as usize;
    if export_rva == 0 {
        return Err("module exports nothing".to_owned());
    }
    Ok((base + export_rva, export_size, base + export_rva))
}

unsafe fn export_entry(
    base: usize,
    export: usize,
    export_size: usize,
    name: &[u8],
) -> Result<(usize, usize, usize), String> {
    let count = unsafe { read_u32((export + 24) as *const u8) } as usize;
    let functions = base + unsafe { read_u32((export + 28) as *const u8) } as usize;
    let names = base + unsafe { read_u32((export + 32) as *const u8) } as usize;
    let ordinals = base + unsafe { read_u32((export + 36) as *const u8) } as usize;
    for index in 0..count {
        let name_rva = unsafe { read_u32((names + index * 4) as *const u8) } as usize;
        let pointer = (base + name_rva) as *const u8;
        let mut length = 0usize;
        while unsafe { *pointer.add(length) } != 0 {
            length += 1;
        }
        let candidate = unsafe { std::slice::from_raw_parts(pointer, length) };
        if candidate != name {
            continue;
        }
        let ordinal = unsafe { read_u16((ordinals + index * 2) as *const u8) } as usize;
        let slot = (functions + ordinal * 4) as *mut u8;
        let rva = unsafe { read_u32(slot) };
        let offset = rva as usize;
        let export_rva = export - base;
        if offset >= export_rva && offset < export_rva + export_size {
            return Err(format!(
                "export {} is forwarded and cannot be hooked directly",
                String::from_utf8_lossy(name)
            ));
        }
        return Ok((slot as usize, base + offset, ordinal));
    }
    Err(format!(
        "module does not export {}",
        String::from_utf8_lossy(name)
    ))
}

unsafe fn allocate_relay(base: usize, image_size: usize, bytes: usize) -> Result<*mut u8, String> {
    let granularity = 0x10000usize;
    let end = base
        .checked_add(image_size)
        .ok_or_else(|| "module image size overflows the address space".to_owned())?;
    let mut cursor = end.next_multiple_of(granularity);
    let limit = base
        .checked_add(0x7fff_0000)
        .ok_or_else(|| "module relay window overflows the address space".to_owned())?;
    while cursor < limit {
        let mut information = MEMORY_BASIC_INFORMATION::default();
        let size = unsafe {
            VirtualQuery(
                Some(cursor as *const c_void),
                &mut information,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if size == 0 {
            cursor += granularity;
            continue;
        }
        let region_base = information.BaseAddress as usize;
        let region_end = region_base.saturating_add(information.RegionSize);
        if information.State == windows::Win32::System::Memory::MEM_FREE
            && region_end.saturating_sub(cursor) >= bytes
            && cursor >= end
        {
            let allocation = unsafe {
                VirtualAlloc(
                    Some(cursor as *const c_void),
                    bytes,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_EXECUTE_READWRITE,
                )
            };
            if !allocation.is_null() {
                let address = allocation as usize;
                if address >= end && address - base < 0x8000_0000 {
                    return Ok(address as *mut u8);
                }
                let _ = unsafe { VirtualFree(allocation, 0, MEM_RELEASE) };
            }
        }
        cursor = region_end
            .max(cursor + granularity)
            .next_multiple_of(granularity);
    }
    Err("no free executable page lies near the module for export relays".to_owned())
}

fn write_relay(stub: *mut u8, target: usize) {
    let code: [u8; 12] = [
        0x48,
        0xb8,
        target as u8,
        (target >> 8) as u8,
        (target >> 16) as u8,
        (target >> 24) as u8,
        (target >> 32) as u8,
        (target >> 40) as u8,
        (target >> 48) as u8,
        (target >> 56) as u8,
        0xff,
        0xe0,
    ];
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), stub, code.len()) };
}

unsafe fn install_exports(hooks: &[ExportHook]) -> Result<(), String> {
    let mut libraries: Vec<(&'static str, usize, usize, Vec<usize>)> = Vec::new();
    for (index, hook) in hooks.iter().enumerate() {
        let position = match libraries.iter().position(|entry| entry.0 == hook.library) {
            Some(position) => position,
            None => {
                let (module, image_size) = unsafe { module_handle(hook.library) }?;
                libraries.push((hook.library, module as usize, image_size, Vec::new()));
                libraries.len() - 1
            }
        };
        libraries[position].3.push(index);
    }
    for (library, base, image_size, indices) in libraries {
        let bytes = indices.len() * 16;
        let page = unsafe { allocate_relay(base, image_size, bytes)? };
        let (export, export_size, _) = unsafe { export_section(base)? };
        for (offset, index) in indices.into_iter().enumerate() {
            let hook = &hooks[index];
            let (slot, original, _) = unsafe { export_entry(base, export, export_size, hook.name) }
                .map_err(|message| format!("{library}: {message}"))?;
            let stub = unsafe { page.add(offset * 16) };
            let stub_address = stub as usize;
            let rva = stub_address
                .checked_sub(base)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| format!("{library}: export relay escapes module RVA range"))?;
            write_relay(stub, hook.replacement);
            match hook
                .original
                .compare_exchange(0, original, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => {}
                Err(existing) if existing == original => {}
                Err(_) => {
                    return Err(format!(
                        "{library}: export hook for {} was already installed with a different entry",
                        String::from_utf8_lossy(hook.name)
                    ));
                }
            }
            let mut protection = PAGE_PROTECTION_FLAGS(0);
            let slot_pointer = slot as *mut c_void;
            unsafe {
                windows::Win32::System::Memory::VirtualProtect(
                    slot_pointer,
                    4,
                    PAGE_READWRITE,
                    &mut protection,
                )
            }
            .map_err(|error| format!("{library}: VirtualProtect export table failed: {error}"))?;
            unsafe { write_u32(slot as *mut u8, rva) };
            let _ = unsafe {
                windows::Win32::System::Memory::VirtualProtect(
                    slot_pointer,
                    4,
                    protection,
                    &mut protection,
                )
            };
        }
    }
    Ok(())
}

unsafe fn install_iat(hooks: &[ExportHook]) -> Result<bool, String> {
    let process = unsafe { GetCurrentProcess() };
    let mut modules = vec![HMODULE::default(); 256];
    loop {
        let mut needed = 0u32;
        unsafe {
            EnumProcessModulesEx(
                process,
                modules.as_mut_ptr(),
                (modules.len() * size_of::<HMODULE>()) as u32,
                &mut needed,
                LIST_MODULES_ALL,
            )
        }
        .map_err(|error| format!("EnumProcessModulesEx failed: {error}"))?;
        let required = (needed as usize).div_ceil(size_of::<HMODULE>());
        if required <= modules.len() {
            modules.truncate(required);
            break;
        }
        modules.resize(required, HMODULE::default());
    }
    let mut own_module = HMODULE::default();
    unsafe {
        GetModuleHandleExW(
            windows::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                | windows::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(install_iat as *const u16),
            &mut own_module,
        )
    }
    .map_err(|error| format!("GetModuleHandleExW failed: {error}"))?;
    let own = own_module.0 as usize;
    let runtime_name: Vec<u16> = "d3d12core.dll".encode_utf16().map(lowercase_unit).collect();
    let mut executable = [0u16; 1024];
    let executable_length = unsafe { GetModuleFileNameW(None, &mut executable) } as usize;
    let executable = lowercase_units(&executable[..executable_length]);
    let directory_end = executable
        .iter()
        .rposition(|character| *character == u16::from(b'\\'))
        .map_or(executable.len(), |index| index + 1);
    let directory = &executable[..directory_end];
    let mut patched = false;
    for module in modules {
        let base = module.0 as usize;
        if base == 0 || base == own {
            continue;
        }
        let mut name = [0u16; 260];
        let length = unsafe { GetModuleBaseNameW(process, Some(module), &mut name) } as usize;
        let lowered_name = lowercase_units(&name[..length]);
        if lowered_name == runtime_name {
            continue;
        }
        let mut path = [0u16; 1024];
        let path_length = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
        let lowered_path = lowercase_units(&path[..path_length]);
        if !lowered_path.starts_with(directory) {
            continue;
        }
        unsafe { patch_module_imports(base as *const u8, hooks, &mut patched)? };
    }
    Ok(patched)
}

fn lowercase_unit(character: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&character) {
        character + 32
    } else {
        character
    }
}

fn lowercase_units(units: &[u16]) -> Vec<u16> {
    units.iter().map(|unit| lowercase_unit(*unit)).collect()
}

unsafe fn patch_module_imports(
    base: *const u8,
    hooks: &[ExportHook],
    patched: &mut bool,
) -> Result<(), String> {
    let pe_offset = unsafe { read_u32(base.add(0x3c)) } as usize;
    if unsafe { read_bytes(base.add(pe_offset), 4) } != b"PE\0\0" {
        return Err("module has no PE header".to_owned());
    }
    let optional = unsafe { base.add(pe_offset + 24) };
    let magic = unsafe { read_u16(optional) };
    let directory_offset = match magic {
        0x20b => 112,
        0x10b => 96,
        _ => return Err("module has no supported PE optional header".to_owned()),
    };
    let import_rva = unsafe { read_u32(optional.add(directory_offset + 8)) } as usize;
    if import_rva == 0 {
        return Ok(());
    }
    let mut descriptor = unsafe { base.add(import_rva) };
    loop {
        let original_thunk = unsafe { read_u32(descriptor) } as usize;
        let name_rva = unsafe { read_u32(descriptor.add(12)) } as usize;
        let first_thunk = unsafe { read_u32(descriptor.add(16)) } as usize;
        if original_thunk == 0 && name_rva == 0 && first_thunk == 0 {
            break;
        }
        let mut module_name = Vec::new();
        let mut cursor = unsafe { base.add(name_rva) };
        loop {
            let byte = unsafe { *cursor };
            if byte == 0 {
                break;
            }
            module_name.push(byte.to_ascii_lowercase());
            cursor = unsafe { cursor.add(1) };
        }
        if hooks.iter().any(|hook| library_matches(hook, &module_name)) {
            let thunk_table = if original_thunk != 0 {
                original_thunk
            } else {
                first_thunk
            };
            let mut index = 0usize;
            loop {
                let thunk = unsafe { read_u64(base.add(thunk_table).add(index * 8)) };
                if thunk == 0 {
                    break;
                }
                if thunk & (1 << 63) == 0 {
                    let hint = unsafe { base.add(thunk as usize + 2) };
                    let mut name = Vec::new();
                    let mut pointer = hint;
                    loop {
                        let byte = unsafe { *pointer };
                        if byte == 0 {
                            break;
                        }
                        name.push(byte);
                        pointer = unsafe { pointer.add(1) };
                    }
                    if let Some((candidate, original_slot)) =
                        import_hook_target(hooks, &module_name, &name)
                    {
                        let entry = unsafe { base.add(first_thunk).add(index * 8) } as *mut u8;
                        let current = unsafe { read_u64(entry) } as usize;
                        let original = if current != 0 {
                            current
                        } else {
                            unsafe { resolve_named_export(&module_name, &name)? }
                        };
                        patch_import_entry(entry, candidate, original_slot, original, patched)?;
                    }
                } else {
                    let ordinal = (thunk & 0xffff) as u16;
                    if let Some((candidate, original_slot, original)) =
                        unsafe { ordinal_hook_target(hooks, &module_name, ordinal)? }
                    {
                        let entry = unsafe { base.add(first_thunk).add(index * 8) } as *mut u8;
                        patch_import_entry(entry, candidate, original_slot, original, patched)?;
                    }
                }
                index += 1;
            }
        }
        descriptor = unsafe { descriptor.add(20) };
    }
    Ok(())
}

unsafe fn load_import_module(module_name: &[u8]) -> Result<HMODULE, String> {
    let wide_module: Vec<u16> = module_name
        .iter()
        .map(|byte| u16::from(*byte))
        .chain(std::iter::once(0))
        .collect();
    unsafe { LoadLibraryW(PCWSTR(wide_module.as_ptr())) }
        .map_err(|error| format!("LoadLibraryW failed: {error}"))
}

unsafe fn resolve_named_export(module_name: &[u8], name: &[u8]) -> Result<usize, String> {
    let module = unsafe { load_import_module(module_name)? };
    let mut terminated = name.to_vec();
    terminated.push(0);
    let proc = unsafe { GetProcAddress(module, PCSTR(terminated.as_ptr())) }
        .ok_or_else(|| "imported module exports no target".to_owned())?;
    Ok(proc as usize)
}

unsafe fn resolve_ordinal_export(module_name: &[u8], ordinal: u16) -> Result<usize, String> {
    let module = unsafe { load_import_module(module_name)? };
    let proc = unsafe { GetProcAddress(module, PCSTR(ordinal as usize as *const u8)) }
        .ok_or_else(|| format!("imported module has no ordinal {ordinal}"))?;
    Ok(proc as usize)
}

fn patch_import_entry(
    entry: *mut u8,
    replacement: usize,
    original_slot: &AtomicUsize,
    original: usize,
    patched: &mut bool,
) -> Result<(), String> {
    let _ = original_slot.compare_exchange(0, original, Ordering::AcqRel, Ordering::Acquire);
    let mut protection = PAGE_PROTECTION_FLAGS(0);
    let ok = unsafe {
        VirtualProtect(
            entry.cast(),
            std::mem::size_of::<usize>(),
            PAGE_READWRITE,
            &mut protection,
        )
    };
    ok.map_err(|error| format!("VirtualProtect failed: {error}"))?;
    unsafe { write_u64(entry, replacement as u64) };
    let _ = unsafe {
        VirtualProtect(
            entry.cast(),
            std::mem::size_of::<usize>(),
            protection,
            &mut protection,
        )
    };
    *patched = true;
    Ok(())
}

unsafe fn ordinal_hook_target(
    hooks: &[ExportHook],
    module_name: &[u8],
    ordinal: u16,
) -> Result<Option<(usize, &'static AtomicUsize, usize)>, String> {
    let candidates: Vec<&ExportHook> = hooks
        .iter()
        .filter(|hook| library_matches(hook, module_name))
        .collect();
    if candidates.is_empty() {
        return Ok(None);
    }
    let resolved = unsafe { resolve_ordinal_export(module_name, ordinal)? };
    for hook in candidates {
        let address = unsafe { resolve_named_export(module_name, hook.name)? };
        if address == resolved {
            return Ok(Some((hook.replacement, hook.original, resolved)));
        }
    }
    Ok(None)
}

fn import_hook_target(
    hooks: &[ExportHook],
    module: &[u8],
    name: &[u8],
) -> Option<(usize, &'static AtomicUsize)> {
    hooks
        .iter()
        .find(|hook| library_matches(hook, module) && hook.name == name)
        .map(|hook| (hook.replacement, hook.original))
}

unsafe fn read_u64(pointer: *const u8) -> u64 {
    let mut bytes = [0u8; 8];
    unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), 8) };
    u64::from_le_bytes(bytes)
}

unsafe fn write_u32(pointer: *mut u8, value: u32) {
    let bytes = value.to_le_bytes();
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, 4) };
}

unsafe fn write_u64(pointer: *mut u8, value: u64) {
    let bytes = value.to_le_bytes();
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, 8) };
}

unsafe fn read_bytes(pointer: *const u8, length: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(pointer, length) }
}
