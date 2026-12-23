use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE,
    PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualQuery,
};
use windows::core::PCWSTR;

pub(super) struct ExportHook {
    pub(super) library: &'static str,
    pub(super) name: &'static [u8],
    pub(super) replacement: usize,
    pub(super) original: &'static AtomicUsize,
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
        let slot = (functions + ordinal * 4) as *mut u32;
        let rva = unsafe { *slot };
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

pub(super) unsafe fn install(hooks: &[ExportHook]) -> Result<(), String> {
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
            unsafe { *(slot as *mut u32) = rva };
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
