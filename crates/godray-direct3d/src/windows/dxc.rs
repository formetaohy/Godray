use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::ID3D12ShaderReflection;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR};

const CLSID_DXC_COMPILER: GUID = GUID::from_values(
    0x73e2_2d93,
    0xe6ce,
    0x47f3,
    [0xb5, 0xbf, 0xf0, 0x66, 0x4f, 0x39, 0xc1, 0xb0],
);
const CLSID_DXC_ASSEMBLER: GUID = GUID::from_values(
    0xd728_db68,
    0xf903,
    0x4f80,
    [0x94, 0xcd, 0xdc, 0xcf, 0x76, 0xec, 0x71, 0x51],
);
const CLSID_DXC_UTILS: GUID = GUID::from_values(
    0x6245_d6af,
    0x66e0,
    0x48fd,
    [0x80, 0xb4, 0x4d, 0x27, 0x17, 0x96, 0x74, 0x8c],
);
const IID_DXC_COMPILER3: GUID = GUID::from_values(
    0x228b_4687,
    0x5a6a,
    0x4730,
    [0x90, 0x0c, 0x97, 0x02, 0xb2, 0x20, 0x3f, 0x54],
);
const IID_DXC_ASSEMBLER: GUID = GUID::from_values(
    0x091f_7a26,
    0x1c1f,
    0x4948,
    [0x90, 0x4b, 0xe6, 0xe3, 0xa8, 0xa7, 0x71, 0xd5],
);
const IID_DXC_UTILS: GUID = GUID::from_values(
    0x4605_c4cb,
    0x2019,
    0x492a,
    [0xad, 0xa4, 0x65, 0xf2, 0x0b, 0xb7, 0xd6, 0x7f],
);
const IID_DXC_RESULT: GUID = GUID::from_values(
    0x5834_6cda,
    0xdde7,
    0x4497,
    [0x94, 0x61, 0x6f, 0x87, 0xaf, 0x5e, 0x06, 0x59],
);
const CLSID_DXC_VALIDATOR: GUID = GUID::from_values(
    0x8ca3_e215,
    0xf728,
    0x4cf3,
    [0x8c, 0xdd, 0x88, 0xaf, 0x91, 0x75, 0x87, 0xa1],
);
const IID_DXC_VALIDATOR: GUID = GUID::from_values(
    0xa6e8_2bd2,
    0x1fd7,
    0x4826,
    [0x98, 0x11, 0x28, 0x57, 0xe7, 0x97, 0xf4, 0x9a],
);
const IID_DXC_VERSION_INFO: GUID = GUID::from_values(
    0xb04f_5b50,
    0x2059,
    0x4f12,
    [0xa8, 0xff, 0xa1, 0xe0, 0xcd, 0xe1, 0xcc, 0x7e],
);

#[repr(C)]
struct DxcBuffer {
    ptr: *const c_void,
    size: usize,
    encoding: u32,
}

type CreateInstance =
    unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

struct ComPtr(*mut c_void);

impl ComPtr {
    fn new(pointer: *mut c_void) -> Option<Self> {
        (!pointer.is_null()).then_some(Self(pointer))
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        unsafe {
            let release = slot::<unsafe extern "system" fn(*mut c_void) -> u32>(self.0, 2);
            release(self.0);
        }
    }
}

unsafe fn slot<T: Copy>(object: *mut c_void, index: usize) -> T {
    let table = unsafe { *(object as *const *const usize) };
    let address = unsafe { *table.add(index) };
    unsafe { std::mem::transmute_copy(&address) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn load_library(path: &std::path::Path) -> Option<windows::Win32::Foundation::HMODULE> {
    let wide = wide(&path.to_string_lossy());
    unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }.ok()
}

fn windows_sdk_candidates() -> Vec<PathBuf> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => return Vec::new(),
    };
    let mut roots = Vec::new();
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(root) = std::env::var(variable) {
            let bin = PathBuf::from(root)
                .join("Windows Kits")
                .join("10")
                .join("bin");
            let Ok(entries) = std::fs::read_dir(&bin) else {
                continue;
            };
            let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name();
                    let parts = name
                        .to_string_lossy()
                        .split('.')
                        .map(str::parse::<u32>)
                        .collect::<Result<Vec<_>, _>>()
                        .ok()?;
                    Some((parts, entry.path()))
                })
                .collect();
            versions.sort_by(|left, right| right.0.cmp(&left.0));
            for (_, path) in versions {
                let candidate = path.join(arch).join("dxcompiler.dll");
                if candidate.is_file() {
                    roots.push(candidate);
                }
            }
        }
    }
    roots
}

fn sdk_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for variable in ["VULKAN_SDK", "VK_SDK_PATH"] {
        if let Ok(root) = std::env::var(variable) {
            let path = PathBuf::from(root).join("Bin").join("dxcompiler.dll");
            if path.is_file() {
                candidates.push(path);
            }
        }
    }
    candidates
}

fn load_create_instance() -> Result<usize, String> {
    let configured = godray_environment::configured_path(godray_environment::Component::Dxc)
        .map_err(|error| error.to_string())?;
    let mut candidates = Vec::new();
    if let Some(path) = configured.filter(|path| path.is_file()) {
        candidates.push(path);
    }
    if let Ok(loader) = std::env::current_exe()
        && let Some(directory) = loader.parent()
    {
        let candidate = directory.join("dxcompiler.dll");
        if candidate.is_file() {
            candidates.push(candidate);
        }
    }
    candidates.extend(windows_sdk_candidates());
    candidates.extend(sdk_candidates());
    let mut module = None;
    for candidate in candidates {
        module = load_library(&candidate);
        if module.is_some() {
            break;
        }
    }
    if module.is_none() {
        module = unsafe { LoadLibraryW(PCWSTR(wide("dxcompiler.dll").as_ptr())) }.ok();
    }
    let module = module.ok_or_else(|| {
        "Direct3D 12 DXIL shader trace requires dxcompiler.dll; run godray init or install the Windows SDK or Vulkan SDK"
            .to_owned()
    })?;
    let entry = unsafe { GetProcAddress(module, PCSTR(c"DxcCreateInstance".as_ptr().cast())) }
        .ok_or_else(|| "dxcompiler.dll does not export DxcCreateInstance".to_owned())?;
    Ok(entry as *const () as usize)
}

fn create_instance(clsid: GUID, iid: GUID) -> Result<ComPtr, String> {
    static ENTRY: OnceLock<Result<usize, String>> = OnceLock::new();
    let address = ENTRY
        .get_or_init(load_create_instance)
        .as_ref()
        .map_err(Clone::clone)?;
    let create: CreateInstance = unsafe { std::mem::transmute(*address) };
    let mut pointer: *mut c_void = std::ptr::null_mut();
    let result = unsafe { create(&clsid, &iid, &mut pointer) };
    if result.0 < 0 {
        return Err(format!(
            "DxcCreateInstance failed: 0x{:08x}",
            result.0 as u32
        ));
    }
    ComPtr::new(pointer).ok_or_else(|| "DxcCreateInstance returned no object".to_owned())
}

fn blob_bytes(blob: &ComPtr) -> Result<Vec<u8>, String> {
    let get_pointer =
        unsafe { slot::<unsafe extern "system" fn(*mut c_void) -> *mut c_void>(blob.raw(), 3) };
    let get_size =
        unsafe { slot::<unsafe extern "system" fn(*mut c_void) -> usize>(blob.raw(), 4) };
    let pointer = unsafe { get_pointer(blob.raw()) };
    let size = unsafe { get_size(blob.raw()) };
    if pointer.is_null() || size == 0 {
        return Ok(Vec::new());
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec())
}

fn result_text(result: &ComPtr) -> Option<String> {
    let get_errors = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT>(result.raw(), 5)
    };
    let mut error: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { get_errors(result.raw(), &mut error) };
    if hr.0 < 0 || error.is_null() {
        return None;
    }
    let error = ComPtr(error);
    let bytes = blob_bytes(&error).ok()?;
    Some(String::from_utf8_lossy(&bytes).trim().to_owned())
}

fn result_output(result: &ComPtr) -> Result<Vec<u8>, String> {
    let get_status = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT>(result.raw(), 3)
    };
    let mut status = 0i32;
    let _ = unsafe { get_status(result.raw(), &mut status) };
    if status < 0 {
        let detail = result_text(result)
            .filter(|detail| !detail.is_empty())
            .unwrap_or_else(|| format!("0x{:08x}", status as u32));
        return Err(detail);
    }
    let get_result = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT>(result.raw(), 4)
    };
    let mut output: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { get_result(result.raw(), &mut output) };
    if hr.0 < 0 || output.is_null() {
        let detail = result_text(result)
            .filter(|detail| !detail.is_empty())
            .unwrap_or_else(|| format!("0x{:08x}", hr.0 as u32));
        return Err(detail);
    }
    blob_bytes(&ComPtr(output))
}

const IR_CACHE_LIMIT: usize = 64;

type IrCache = std::sync::Mutex<std::collections::VecDeque<(u64, Vec<u8>, String)>>;

fn ir_key(bytecode: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytecode.hash(&mut hasher);
    hasher.finish()
}

fn ir_cache() -> &'static IrCache {
    static CACHE: OnceLock<IrCache> = OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::new()))
}

fn cached_ir(key: u64, bytecode: &[u8]) -> Option<String> {
    let cache = ir_cache().lock().ok()?;
    cache
        .iter()
        .position(|(entry_key, entry_bytes, _)| {
            *entry_key == key && entry_bytes.as_slice() == bytecode
        })
        .map(|position| cache[position].2.clone())
}

fn store_cached_ir(key: u64, bytecode: &[u8], ir: &str) {
    let Ok(mut cache) = ir_cache().lock() else {
        return;
    };
    if let Some(position) = cache.iter().position(|(entry_key, entry_bytes, _)| {
        *entry_key == key && entry_bytes.as_slice() == bytecode
    }) {
        if let Some(entry) = cache.remove(position) {
            cache.push_back(entry);
        }
        return;
    }
    if cache.len() >= IR_CACHE_LIMIT {
        cache.pop_front();
    }
    cache.push_back((key, bytecode.to_vec(), ir.to_owned()));
}

pub fn disassemble_ir(bytecode: &[u8]) -> Result<String, String> {
    if bytecode.is_empty() {
        return Err("Direct3D 12 shader bytecode is empty".to_owned());
    }
    let key = ir_key(bytecode);
    if let Some(ir) = cached_ir(key, bytecode) {
        return Ok(ir);
    }
    let ir = disassemble_ir_uncached(bytecode)?;
    store_cached_ir(key, bytecode, &ir);
    Ok(ir)
}

fn disassemble_ir_uncached(bytecode: &[u8]) -> Result<String, String> {
    let compiler = create_instance(CLSID_DXC_COMPILER, IID_DXC_COMPILER3)?;
    let disassemble = unsafe {
        slot::<
            unsafe extern "system" fn(
                *mut c_void,
                *const DxcBuffer,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT,
        >(compiler.raw(), 4)
    };
    let buffer = DxcBuffer {
        ptr: bytecode.as_ptr().cast(),
        size: bytecode.len(),
        encoding: 0,
    };
    let mut result: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { disassemble(compiler.raw(), &buffer, &IID_DXC_RESULT, &mut result) };
    if hr.0 < 0 || result.is_null() {
        return Err(format!(
            "Direct3D 12 DXIL disassembly failed: 0x{:08x}",
            hr.0 as u32
        ));
    }
    let result = ComPtr(result);
    let bytes = result_output(&result)
        .map_err(|detail| format!("Direct3D 12 DXIL disassembly failed: {detail}"))?;
    String::from_utf8(bytes)
        .map_err(|_| "Direct3D 12 DXIL disassembly returned invalid UTF-8".to_owned())
}

pub fn create_shader_reflection_interface(
    bytecode: &[u8],
) -> Result<ID3D12ShaderReflection, String> {
    if bytecode.is_empty() {
        return Err("shader bytecode is empty".to_owned());
    }
    let utils = create_instance(CLSID_DXC_UTILS, IID_DXC_UTILS)?;
    let create_reflection = unsafe {
        slot::<
            unsafe extern "system" fn(
                *mut c_void,
                *const DxcBuffer,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT,
        >(utils.raw(), 13)
    };
    let buffer = DxcBuffer {
        ptr: bytecode.as_ptr().cast(),
        size: bytecode.len(),
        encoding: 0,
    };
    let iid = ID3D12ShaderReflection::IID;
    let mut pointer: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { create_reflection(utils.raw(), &buffer, &iid, &mut pointer) };
    if hr.0 < 0 || pointer.is_null() {
        return Err(format!("DXC reflection failed: 0x{:08x}", hr.0 as u32));
    }
    Ok(unsafe { ID3D12ShaderReflection::from_raw(pointer) })
}

pub fn assemble_container(ir: &str) -> Result<Vec<u8>, String> {
    let utils = create_instance(CLSID_DXC_UTILS, IID_DXC_UTILS)?;
    let ir = align_validator_version(ir)?;
    let blob = create_blob(&utils, ir.as_bytes(), 65001)?;
    let assembler = create_instance(CLSID_DXC_ASSEMBLER, IID_DXC_ASSEMBLER)?;
    let assemble = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT>(
            assembler.raw(),
            3,
        )
    };
    let mut result: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { assemble(assembler.raw(), blob.raw(), &mut result) };
    if hr.0 < 0 || result.is_null() {
        return Err(format!(
            "Direct3D 12 DXIL assembly failed: 0x{:08x}",
            hr.0 as u32
        ));
    }
    let result = ComPtr(result);
    let bytes = result_output(&result)
        .map_err(|detail| format!("Direct3D 12 DXIL assembly failed: {detail}"))?;
    validate_container(&utils, &bytes)
}

fn create_blob(utils: &ComPtr, bytes: &[u8], code_page: u32) -> Result<ComPtr, String> {
    let create_blob = unsafe {
        slot::<
            unsafe extern "system" fn(
                *mut c_void,
                *const c_void,
                u32,
                u32,
                *mut *mut c_void,
            ) -> HRESULT,
        >(utils.raw(), 6)
    };
    let size =
        u32::try_from(bytes.len()).map_err(|_| "Direct3D 12 DXIL blob is too large".to_owned())?;
    let mut blob: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        create_blob(
            utils.raw(),
            bytes.as_ptr().cast(),
            size,
            code_page,
            &mut blob,
        )
    };
    if hr.0 < 0 || blob.is_null() {
        return Err(format!(
            "Direct3D 12 DXIL blob creation failed: 0x{:08x}",
            hr.0 as u32
        ));
    }
    ComPtr::new(blob).ok_or_else(|| "Direct3D 12 DXIL blob creation returned no blob".to_owned())
}

fn validate_container(utils: &ComPtr, container: &[u8]) -> Result<Vec<u8>, String> {
    let blob = create_blob(utils, container, 0)?;
    let validator = create_instance(CLSID_DXC_VALIDATOR, IID_DXC_VALIDATOR)?;
    let validate = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut *mut c_void) -> HRESULT>(
            validator.raw(),
            3,
        )
    };
    let mut result: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { validate(validator.raw(), blob.raw(), 0, &mut result) };
    if hr.0 < 0 || result.is_null() {
        let detail = if !result.is_null() {
            ComPtr(result)
                .into_text()
                .unwrap_or_else(|| format!("0x{:08x}", hr.0 as u32))
        } else {
            format!("0x{:08x}", hr.0 as u32)
        };
        return Err(format!("Direct3D 12 DXIL validation failed: {detail}"));
    }
    let result = ComPtr(result);
    result_output(&result).map_err(|detail| format!("Direct3D 12 DXIL validation failed: {detail}"))
}

impl ComPtr {
    fn into_text(self) -> Option<String> {
        let text = result_text(&self)?;
        (!text.is_empty()).then_some(text)
    }
}

fn validator_version() -> Result<(u32, u32), String> {
    static VERSION: OnceLock<Result<(u32, u32), String>> = OnceLock::new();
    VERSION.get_or_init(query_validator_version).clone()
}

fn query_validator_version() -> Result<(u32, u32), String> {
    let validator = create_instance(CLSID_DXC_VALIDATOR, IID_DXC_VALIDATOR)?;
    let query = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT>(
            validator.raw(),
            0,
        )
    };
    let mut info: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { query(validator.raw(), &IID_DXC_VERSION_INFO, &mut info) };
    if hr.0 < 0 || info.is_null() {
        return Err(format!(
            "Direct3D 12 DXIL validator does not report its version: 0x{:08x}",
            hr.0 as u32
        ));
    }
    let info = ComPtr(info);
    let get_version = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT>(info.raw(), 3)
    };
    let mut major = 0u32;
    let mut minor = 0u32;
    let hr = unsafe { get_version(info.raw(), &mut major, &mut minor) };
    if hr.0 < 0 {
        return Err(format!(
            "Direct3D 12 DXIL validator version query failed: 0x{:08x}",
            hr.0 as u32
        ));
    }
    Ok((major, minor))
}

fn align_validator_version(ir: &str) -> Result<String, String> {
    let Some(node) = ir.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == "!dx.valver")
            .then(|| metadata_node_id(value))
            .flatten()
    }) else {
        return Ok(ir.to_owned());
    };
    let definition = ir.lines().enumerate().find_map(|(index, line)| {
        let (name, value) = line.split_once('=')?;
        let id = name.trim().strip_prefix('!')?.parse::<u32>().ok()?;
        (id == node).then(|| metadata_int_pair(value).map(|pair| (pair, index)))?
    });
    let Some(((major, minor), position)) = definition else {
        return Ok(ir.to_owned());
    };
    let (target_major, target_minor) = validator_version()?;
    if (major, minor) <= (target_major, target_minor) {
        return Ok(ir.to_owned());
    }
    let target = format!("!{node} = !{{i32 {target_major}, i32 {target_minor}}}");
    let mut output = String::with_capacity(ir.len() + target.len());
    for (index, line) in ir.lines().enumerate() {
        if index == position {
            output.push_str(&target);
        } else {
            output.push_str(line);
        }
        output.push('\n');
    }
    if !ir.ends_with('\n') {
        output.pop();
    }
    Ok(output)
}

fn metadata_node_id(text: &str) -> Option<u32> {
    let inner = text.trim().strip_prefix("!{")?.strip_suffix('}')?.trim();
    inner.strip_prefix('!')?.parse().ok()
}

fn metadata_int_pair(text: &str) -> Option<(u32, u32)> {
    let inner = text.trim().strip_prefix("!{")?.strip_suffix('}')?;
    let mut parts = inner.split(',').map(str::trim);
    let first = parts.next()?.strip_prefix("i32 ")?.trim().parse().ok()?;
    let second = parts.next()?.strip_prefix("i32 ")?.trim().parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((first, second))
}
