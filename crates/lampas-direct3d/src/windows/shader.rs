use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{HRESULT, PCSTR, PCWSTR};

const D3DCOMPILER: &str = "d3dcompiler_47.dll";

#[repr(C)]
struct BlobVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_buffer_pointer: unsafe extern "system" fn(*mut c_void) -> *mut c_void,
    get_buffer_size: unsafe extern "system" fn(*mut c_void) -> usize,
}

type Disassemble =
    unsafe extern "system" fn(*const c_void, usize, u32, PCSTR, *mut *mut c_void) -> HRESULT;

fn load_disassemble() -> Result<usize, String> {
    let mut wide: Vec<u16> = D3DCOMPILER.encode_utf16().collect();
    wide.push(0);
    let module = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }
        .map_err(|error| format!("LoadLibraryW({D3DCOMPILER}) failed: {error}"))?;
    let entry = unsafe { GetProcAddress(module, PCSTR(c"D3DDisassemble".as_ptr().cast())) }
        .ok_or_else(|| format!("{D3DCOMPILER} does not export D3DDisassemble"))?;
    Ok(entry as *const () as usize)
}

fn disassemble_function() -> Result<Disassemble, String> {
    static FUNCTION: OnceLock<Result<usize, String>> = OnceLock::new();
    let address = FUNCTION
        .get_or_init(load_disassemble)
        .as_ref()
        .map_err(Clone::clone)?;
    Ok(unsafe { std::mem::transmute::<usize, Disassemble>(*address) })
}

pub fn disassemble_dxil(code: &[u8]) -> Result<String, String> {
    if code.is_empty() {
        return Err("Direct3D 12 shader bytecode is empty".to_owned());
    }
    if lampas_shader::dxil::is_dxil_container(code) {
        return super::dxc::disassemble_ir(code);
    }
    let function = disassemble_function()?;
    let mut blob: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        function(
            code.as_ptr().cast::<c_void>(),
            code.len(),
            0,
            PCSTR(std::ptr::null()),
            &mut blob,
        )
    };
    if result.0 < 0 || blob.is_null() {
        return Err(format!("D3DDisassemble failed: 0x{:08x}", result.0));
    }
    let table = unsafe { *(blob as *const *const BlobVtbl) };
    let vtable = unsafe { &*table };
    let pointer = unsafe { (vtable.get_buffer_pointer)(blob) };
    let size = unsafe { (vtable.get_buffer_size)(blob) };
    let text = if pointer.is_null() || size == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) })
            .into_owned()
    };
    unsafe { (vtable.release)(blob) };
    Ok(text)
}
