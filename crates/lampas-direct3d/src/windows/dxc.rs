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
    let configured = lampas_environment::configured_path(lampas_environment::Component::Dxc)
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
        "Direct3D 12 DXIL shader trace requires dxcompiler.dll; run lampas init or install the Windows SDK or Vulkan SDK"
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

#[cfg(test)]
mod tests {
    const VERTEX_IR: &str = r##"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @main() {
  %1 = call i32 @dx.op.loadInput.i32(i32 4, i32 2, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %2 = call float @dx.op.loadInput.f32(i32 4, i32 1, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %3 = call float @dx.op.loadInput.f32(i32 4, i32 1, i32 0, i8 1, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %4 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %5 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 1, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %6 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 2, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %4)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 1, float %5)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 2, float %6)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 3, float 1.000000e+00)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 0, float %2)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 1, float %3)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.i32(i32 5, i32 2, i32 0, i8 0, i32 %1)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  ret void
}

; Function Attrs: nounwind readnone
declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32) #0

; Function Attrs: nounwind readnone
declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32) #0

; Function Attrs: nounwind
declare void @dx.op.storeOutput.f32(i32, i32, i32, i8, float) #1

; Function Attrs: nounwind
declare void @dx.op.storeOutput.i32(i32, i32, i32, i8, i32) #1

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.viewIdState = !{!4}
!dx.entryPoints = !{!5}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{i32 1, i32 9}
!3 = !{!"vs", i32 6, i32 0}
!4 = !{[11 x i32] [i32 9, i32 9, i32 1, i32 2, i32 4, i32 0, i32 16, i32 32, i32 0, i32 0, i32 256]}
!5 = !{void ()* @main, !"main", !6, null, null}
!6 = !{!7, !15, null}
!7 = !{!8, !11, !13}
!8 = !{i32 0, !"POSITION", i8 9, i8 0, !9, i8 0, i32 1, i8 3, i32 0, i8 0, !10}
!9 = !{i32 0}
!10 = !{i32 3, i32 7}
!11 = !{i32 1, !"TEXCOORD", i8 9, i8 0, !9, i8 0, i32 1, i8 2, i32 1, i8 0, !12}
!12 = !{i32 3, i32 3}
!13 = !{i32 2, !"SV_VertexID", i8 5, i8 1, !9, i8 0, i32 1, i8 1, i32 2, i8 0, !14}
!14 = !{i32 3, i32 1}
!15 = !{!16, !18, !19}
!16 = !{i32 0, !"SV_Position", i8 9, i8 3, !9, i8 4, i32 1, i8 4, i32 0, i8 0, !17}
!17 = !{i32 3, i32 15}
!18 = !{i32 1, !"TEXCOORD", i8 9, i8 0, !9, i8 2, i32 1, i8 2, i32 1, i8 0, !12}
!19 = !{i32 2, !"COLOR", i8 5, i8 0, !9, i8 1, i32 1, i8 1, i32 2, i8 0, !14}"##;

    #[test]
    fn pristine_ir_round_trip_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("pristine dxc IR must validate");
        }
    }

    #[test]
    fn instrumented_output_ir_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        let instrumented = lampas_shader::dxil::meshout::instrument_output(
            VERTEX_IR,
            lampas_shader::dxil::meshout::OutputMapping {
                span: 4,
                vertex_base: 0,
                instance_base: 0,
            },
            0,
        )
        .expect("instrumented");
        super::assemble_container(&instrumented.ir).expect("instrumented container must validate");
    }

    fn mesh_fixture_ir() -> Option<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lampas-shader/tests/fixtures/ms65.dxil");
        let bytes = std::fs::read(path).ok()?;
        super::disassemble_ir(&bytes).ok()
    }

    #[test]
    fn instrumented_mesh_ir_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        let Some(ir) = mesh_fixture_ir() else {
            return;
        };
        for addressing in [
            lampas_shader::dxil::msout::MeshAddressing::Linear { dims: [3, 2, 1] },
            lampas_shader::dxil::msout::MeshAddressing::Ticket,
        ] {
            let instrumented = lampas_shader::dxil::msout::instrument_mesh(&ir, addressing, 0)
                .expect("instrumented");
            super::assemble_container(&instrumented.ir)
                .expect("instrumented mesh container must validate");
        }
    }

    const TASK_IR: &str = r##"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%struct.Payload = type { i32 }

@"\01?payload@@3UPayload@@A" = external addrspace(3) global %struct.Payload, align 4

define void @main() {
  %1 = call i32 @dx.op.threadIdInGroup.i32(i32 95, i32 0)  ; ThreadIdInGroup(component)
  %2 = icmp eq i32 %1, 0
  br i1 %2, label %3, label %4

; <label>:3                                       ; preds = %0
  store i32 3, i32 addrspace(3)* getelementptr inbounds (%struct.Payload, %struct.Payload addrspace(3)* @"\01?payload@@3UPayload@@A", i32 0, i32 0), align 4, !tbaa !8
  br label %4

; <label>:4                                       ; preds = %3, %0
  call void @dx.op.barrier(i32 80, i32 9)  ; Barrier(barrierMode)
  call void @dx.op.dispatchMesh.struct.Payload(i32 173, i32 2, i32 1, i32 1, %struct.Payload addrspace(3)* nonnull @"\01?payload@@3UPayload@@A")  ; DispatchMesh(threadGroupCountX,threadGroupCountY,threadGroupCountZ,payload)
  ret void
}

; Function Attrs: nounwind readnone
declare i32 @dx.op.threadIdInGroup.i32(i32, i32) #0

; Function Attrs: noduplicate nounwind
declare void @dx.op.barrier(i32, i32) #1

; Function Attrs: nounwind
declare void @dx.op.dispatchMesh.struct.Payload(i32, i32, i32, i32, %struct.Payload addrspace(3)*) #2

attributes #0 = { nounwind readnone }
attributes #1 = { noduplicate nounwind }
attributes #2 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.entryPoints = !{!4}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 5}
!2 = !{i32 1, i32 9}
!3 = !{!"as", i32 6, i32 5}
!4 = !{void ()* @main, !"main", null, null, !5}
!5 = !{i32 10, !6}
!6 = !{!7, i32 4}
!7 = !{i32 4, i32 1, i32 1}
!8 = !{!9, !9, i64 0}
!9 = !{!"int", !10, i64 0}
!10 = !{!"omnipotent char", !11, i64 0}
!11 = !{!"Simple C/C++ TBAA"}
"##;

    #[test]
    fn pristine_task_ir_round_trip_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        super::assemble_container(TASK_IR).expect("pristine task IR must validate");
    }

    #[test]
    fn instrumented_task_ir_passes_validator() {
        if super::assemble_container(TASK_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        let instrumented = lampas_shader::dxil::msout::instrument_task(
            TASK_IR,
            lampas_shader::dxil::msout::MeshAddressing::Linear { dims: [2, 1, 1] },
            0,
        )
        .expect("instrumented");
        super::assemble_container(&instrumented.ir)
            .expect("instrumented task container must validate");
    }

    fn stage_fixture_ir(name: &str) -> Option<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lampas-shader/tests/fixtures")
            .join(name);
        std::fs::read_to_string(path).ok()
    }

    #[test]
    fn instrumented_stage_outputs_pass_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        let Some(vs) = stage_fixture_ir("d3d_geometry_probe_vs.ll") else {
            return;
        };
        let specialized = lampas_shader::dxil::meshout::specialize_instance_id_ir(&vs, 2)
            .expect("specialize")
            .expect("instance id element");
        super::assemble_container(&specialized).expect("specialized vertex container validates");
        let Some(gs) = stage_fixture_ir("d3d_geometry_probe_gs.ll") else {
            return;
        };
        for addressing in [
            lampas_shader::dxil::meshout::GeometryAddressing::Primitive {
                input_primitives: 2,
            },
            lampas_shader::dxil::meshout::GeometryAddressing::Ticket { capacity: 12 },
        ] {
            let instrumented =
                lampas_shader::dxil::meshout::instrument_geometry_output(&gs, addressing, 0)
                    .expect("geometry instrumentation");
            super::assemble_container(&instrumented.ir)
                .expect("instrumented geometry container must validate");
        }
        let Some(hs) = stage_fixture_ir("d3d_geometry_probe_hs.ll") else {
            return;
        };
        let instrumented = lampas_shader::dxil::meshout::instrument_control_output(&hs, 4, 0)
            .expect("hull instrumentation");
        super::assemble_container(&instrumented.ir)
            .expect("instrumented hull container must validate");
        let Some(ds) = stage_fixture_ir("d3d_geometry_probe_ds.ll") else {
            return;
        };
        let instrumented = lampas_shader::dxil::meshout::instrument_domain_output(&ds, 100, 0)
            .expect("domain instrumentation");
        super::assemble_container(&instrumented.ir)
            .expect("instrumented domain container must validate");
    }

    #[test]
    fn instrumented_access_trace_ir_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/d3d_access_probe.dxil");
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let ir = super::disassemble_ir(&bytes).expect("access probe disassembly");
        let instrumented = lampas_shader::dxil::access_trace::instrument(
            &ir,
            lampas_shader::trace::TraceStage::Compute,
            16,
            0,
        )
        .expect("access instrumentation");
        assert_eq!(instrumented.sites, 5);
        assert!(!instrumented.unresolved);
        assert!(instrumented.uav_slot < 8);
        super::assemble_container(&instrumented.ir)
            .expect("instrumented access container must validate");
    }

    #[test]
    fn instrumented_library_access_trace_ir_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            return;
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lampas-shader/tests/fixtures/lib_uav.dxil");
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let ir = super::disassemble_ir(&bytes).expect("library disassembly");
        let access = lampas_shader::access::dxil_ir(&ir).expect("library static access");
        assert!(access.complete);
        assert!(
            access
                .access(lampas_shader::access::BindingClass::UnorderedAccess, 0, 0)
                .is_some_and(|role| role.write)
        );
        let instrumented = lampas_shader::dxil::access_trace::instrument_library(
            &ir,
            "RayGen",
            lampas_shader::trace::TraceStage::RayGeneration,
            16,
            0,
        )
        .expect("library access instrumentation");
        assert_eq!(instrumented.sites, 1);
        assert!(!instrumented.unresolved);
        super::assemble_container(&instrumented.ir)
            .expect("instrumented library access container must validate");
    }

    #[test]
    fn instrumented_heap_access_trace_ir_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/d3d_access_heap_probe.dxil");
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let ir = super::disassemble_ir(&bytes).expect("heap access probe disassembly");
        let access = lampas_shader::access::dxil_ir(&ir).expect("heap static access");
        assert!(access.complete);
        assert!(
            access
                .access(lampas_shader::access::BindingClass::UnorderedAccess, 0, 0)
                .is_some_and(|role| role.read)
        );
        assert!(
            access
                .heap_writes
                .contains(&lampas_shader::access::HeapIndex::new(
                    lampas_shader::HeapKind::Resource,
                    None
                ))
        );
        let heap_bindings = lampas_shader::dxil::heap::bindings(&ir);
        assert!(
            heap_bindings.iter().any(|binding| {
                binding.heap == lampas_shader::HeapKind::Resource
                    && binding.index.is_none()
                    && binding.kind
                        == lampas_shader::BindingKind::StorageBuffer { read_only: false }
            }),
            "{heap_bindings:?}"
        );
        let instrumented = lampas_shader::dxil::access_trace::instrument(
            &ir,
            lampas_shader::trace::TraceStage::Compute,
            16,
            0,
        )
        .expect("heap access instrumentation");
        assert_eq!(instrumented.sites, 2);
        assert!(!instrumented.unresolved);
        assert!(instrumented.ir.contains("@dx.op.createHandleFromHeap"));
        super::assemble_container(&instrumented.ir)
            .expect("instrumented heap access container must validate");
    }

    #[test]
    fn instrumented_message_ir_passes_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            panic!("dxcompiler unavailable for validation");
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lampas-shader/tests/fixtures/dxil_message_probe.ll");
        let Ok(ir) = std::fs::read_to_string(path) else {
            return;
        };
        let instrumented = lampas_shader::dxil::message::instrument(
            &ir,
            lampas_shader::trace::TraceStage::Compute,
            0,
            8,
            0,
        )
        .expect("message instrumentation")
        .expect("probe carries messages");
        assert_eq!(instrumented.sites.len(), 2);
        super::assemble_container(&instrumented.ir)
            .expect("instrumented message container must validate");
        let instrumented = lampas_shader::dxil::message::instrument(
            &ir,
            lampas_shader::trace::TraceStage::Compute,
            4,
            8,
            1 << 7,
        )
        .expect("reserved message instrumentation")
        .expect("probe carries messages");
        assert_eq!(instrumented.uav_slot, 6);
        super::assemble_container(&instrumented.ir)
            .expect("reserved message container must validate");
    }

    #[test]
    fn instrumented_geometry_library_outputs_pass_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            return;
        }
        let Some(ir) = stage_fixture_ir("d3d_geometry_library_probe.ll") else {
            return;
        };
        let vertex = lampas_shader::dxil::meshout::instrument_library_output(
            &ir,
            "vs_main",
            lampas_shader::dxil::meshout::OutputMapping {
                span: 4,
                vertex_base: 1,
                instance_base: 0,
            },
            0,
        )
        .expect("library vertex instrumentation");
        super::assemble_container(&vertex.ir)
            .expect("instrumented library vertex container must validate");
        let geometry = lampas_shader::dxil::meshout::instrument_library_geometry_output(
            &ir,
            "gs_main",
            lampas_shader::dxil::meshout::GeometryAddressing::Ticket { capacity: 12 },
            0,
        )
        .expect("library geometry instrumentation");
        super::assemble_container(&geometry.ir)
            .expect("instrumented library geometry container must validate");
        let hull =
            lampas_shader::dxil::meshout::instrument_library_control_output(&ir, "hs_main", 4, 0)
                .expect("library hull instrumentation");
        super::assemble_container(&hull.ir)
            .expect("instrumented library hull container must validate");
        let domain =
            lampas_shader::dxil::meshout::instrument_library_domain_output(&ir, "ds_main", 100, 0)
                .expect("library domain instrumentation");
        super::assemble_container(&domain.ir)
            .expect("instrumented library domain container must validate");
        let specialized =
            lampas_shader::dxil::meshout::specialize_instance_id_library(&ir, "vs_main", 2)
                .expect("library vertex specialization")
                .expect("vertex export reads instance id");
        super::assemble_container(&specialized)
            .expect("specialized library vertex container must validate");
    }

    #[test]
    fn instrumented_library_counts_pass_validator() {
        if super::assemble_container(VERTEX_IR).is_err() {
            return;
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lampas-shader/tests/fixtures/hit_lib63.dxil");
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let ir = super::disassemble_ir(&bytes).expect("library disassembly");
        let export = lampas_shader::dxil::trace::library_exports(&ir)
            .expect("library exports")
            .into_iter()
            .next()
            .expect("library has an export");
        let instrumented =
            lampas_shader::dxil::counts::instrument_library(&ir, &export.name, export.stage, 0)
                .expect("library count instrumentation");
        super::assemble_container(&instrumented.ir)
            .expect("instrumented library container must validate");
    }
}
