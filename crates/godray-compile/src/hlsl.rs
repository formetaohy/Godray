use std::path::Path;
use std::path::PathBuf;

use crate::{Error, tool::Scratch};

pub fn compile_spirv(
    source: &str,
    source_path: Option<&Path>,
    profile: &str,
    entry_point: &str,
) -> Result<Vec<u32>, Error> {
    let bytes = compile(source, source_path, profile, Some(entry_point), true)?;
    spirv_words(&bytes)
}

pub fn compile_dxbc(
    source: &str,
    source_path: Option<&Path>,
    profile: &str,
    entry_point: &str,
) -> Result<Vec<u8>, Error> {
    #[cfg(windows)]
    {
        native::compile_dxbc(source, source_path, profile, entry_point)
    }
    #[cfg(not(windows))]
    {
        let _ = (source, source_path, profile, entry_point);
        Err(Error::Unsupported(
            "Direct3D shader source compilation requires Windows".to_owned(),
        ))
    }
}

pub fn compile_dxil(
    source: &str,
    source_path: Option<&Path>,
    profile: &str,
    entry_point: Option<&str>,
) -> Result<Vec<u8>, Error> {
    let bytes = compile(source, source_path, profile, entry_point, false)?;
    if !godray_shader::dxil::is_dxil_container(&bytes) {
        return Err(Error::Compile(
            "shader compiler produced no DXIL container".to_owned(),
        ));
    }
    Ok(bytes)
}

fn compile(
    source: &str,
    source_path: Option<&Path>,
    profile: &str,
    entry_point: Option<&str>,
    spirv: bool,
) -> Result<Vec<u8>, Error> {
    #[cfg(windows)]
    {
        match native::compile(source, source_path, profile, entry_point, spirv) {
            Ok(bytes) => Ok(bytes),
            Err(native::Failure::Failed(message)) => Err(Error::Compile(message)),
            Err(native::Failure::Unavailable(reason)) => match find_dxc() {
                Some(executable) => {
                    let bytes = run_dxc(
                        &executable,
                        source,
                        source_path,
                        profile,
                        entry_point,
                        spirv,
                    )?;
                    if spirv {
                        validate_spirv(&bytes)?;
                    }
                    Ok(bytes)
                }
                None => {
                    let locations = crate::tool::searched_tool_locations();
                    Err(Error::CompilerMissing(format!(
                        "HLSL compilation requires DXC (dxcompiler.dll or dxc): {reason}; searched configured environment, loader directory, Windows SDK, {locations}; run `godray init --component dxc` or install DXC"
                    )))
                }
            },
        }
    }
    #[cfg(not(windows))]
    {
        let executable = find_dxc().ok_or_else(|| {
            let locations = crate::tool::searched_tool_locations();
            Error::CompilerMissing(format!(
                "HLSL compilation requires dxc; searched configured environment, loader directory, {locations}; install DXC or place dxc on PATH"
            ))
        })?;
        let bytes = run_dxc(
            &executable,
            source,
            source_path,
            profile,
            entry_point,
            spirv,
        )?;
        if spirv {
            validate_spirv(&bytes)?;
        }
        Ok(bytes)
    }
}

fn find_dxc() -> Option<PathBuf> {
    if let Ok(configured) = godray_environment::configured_path(godray_environment::Component::Dxc)
        && let Some(path) = configured
    {
        if path.is_file() && path.extension().is_some_and(|extension| extension == "exe") {
            return Some(path);
        }
        if let Some(directory) = path.parent() {
            let candidate = directory.join(crate::tool::tool_file_name("dxc"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Ok(loader) = std::env::current_exe()
        && let Some(directory) = loader.parent()
    {
        let candidate = directory.join(crate::tool::tool_file_name("dxc"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    crate::tool::find_tool("dxc")
}

fn run_dxc(
    executable: &Path,
    source: &str,
    source_path: Option<&Path>,
    profile: &str,
    entry_point: Option<&str>,
    spirv: bool,
) -> Result<Vec<u8>, Error> {
    let scratch = Scratch::new("dxc")?;
    let input = scratch.path().join("shader.hlsl");
    let output = scratch.path().join("shader.bin");
    std::fs::write(&input, source.as_bytes())?;
    let mut command = std::process::Command::new(executable);
    command.arg("-T").arg(profile).arg("-Fo").arg(&output);
    if let Some(entry_point) = entry_point {
        command.arg("-E").arg(entry_point);
    }
    if spirv {
        command.arg("-spirv");
    }
    if let Some(directory) = source_path.and_then(Path::parent)
        && !directory.as_os_str().is_empty()
    {
        command.arg("-I").arg(directory);
    }
    command.arg(&input);
    let result = command
        .output()
        .map_err(|error| Error::Compile(format!("dxc launch failed: {error}")))?;
    if !result.status.success() {
        let detail = format!(
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return Err(Error::Compile(format!(
            "HLSL compilation failed: {}",
            detail.trim()
        )));
    }
    Ok(std::fs::read(&output)?)
}

fn spirv_words(bytes: &[u8]) -> Result<Vec<u32>, Error> {
    validate_spirv(bytes)?;
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}

fn validate_spirv(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() < 20 || !bytes.len().is_multiple_of(4) {
        return Err(Error::Compile(format!(
            "shader compiler produced {} bytes of malformed SPIR-V",
            bytes.len()
        )));
    }
    let magic = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes"));
    if magic != 0x0723_0203 {
        return Err(Error::Compile(
            "shader compiler produced no SPIR-V module".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(windows)]
mod native {
    use std::cell::Cell;
    use std::ffi::{OsString, c_void};
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{GUID, HRESULT, PCSTR, PCWSTR};

    use crate::Error;

    const CLSID_DXC_COMPILER: GUID = GUID::from_values(
        0x73e2_2d93,
        0xe6ce,
        0x47f3,
        [0xb5, 0xbf, 0xf0, 0x66, 0x4f, 0x39, 0xc1, 0xb0],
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
    const IID_IUNKNOWN: GUID = GUID::from_u128(0x0000_0000_0000_0000_c000_0000_0000_0046);
    const IID_DXC_INCLUDE_HANDLER: GUID = GUID::from_values(
        0x7f61_fc7d,
        0x950d,
        0x467f,
        [0xb3, 0xe3, 0x3c, 0x02, 0xfb, 0x49, 0x18, 0x7c],
    );
    const D3D_COMPILER: &str = "d3dcompiler_47.dll";

    #[repr(C)]
    struct DxcBuffer {
        ptr: *const c_void,
        size: usize,
        encoding: u32,
    }

    #[repr(C)]
    struct ShaderMacro {
        name: *const u8,
        definition: *const u8,
    }

    pub(super) enum Failure {
        Unavailable(String),
        Failed(String),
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

    fn load_library(path: &Path) -> Option<HMODULE> {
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
            let Ok(root) = std::env::var(variable) else {
                continue;
            };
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
            "dxcompiler.dll was not found in the loader path, Windows SDK, configured environment, or Vulkan SDK"
                .to_owned()
        })?;
        let entry = unsafe { GetProcAddress(module, PCSTR(c"DxcCreateInstance".as_ptr().cast())) }
            .ok_or_else(|| "dxcompiler.dll does not export DxcCreateInstance".to_owned())?;
        Ok(entry as *const () as usize)
    }

    fn create_instance(clsid: GUID, iid: GUID) -> Result<ComPtr, Failure> {
        static ENTRY: OnceLock<Result<usize, String>> = OnceLock::new();
        let address = ENTRY
            .get_or_init(load_create_instance)
            .as_ref()
            .map_err(|reason| Failure::Unavailable(reason.clone()))?;
        let create: CreateInstance = unsafe { std::mem::transmute(*address) };
        let mut pointer: *mut c_void = std::ptr::null_mut();
        let result = unsafe { create(&clsid, &iid, &mut pointer) };
        if result.0 < 0 {
            return Err(Failure::Failed(format!(
                "DxcCreateInstance failed: 0x{:08x}",
                result.0 as u32
            )));
        }
        ComPtr::new(pointer)
            .ok_or_else(|| Failure::Failed("DxcCreateInstance returned no object".to_owned()))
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
            slot::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT>(
                result.raw(),
                5,
            )
        };
        let mut error: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { get_errors(result.raw(), &mut error) };
        if hr.0 < 0 || error.is_null() {
            return None;
        }
        let error = ComPtr(error);
        let bytes = blob_bytes(&error).ok()?;
        let text = String::from_utf8_lossy(&bytes).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn result_output(result: &ComPtr) -> Result<Vec<u8>, String> {
        let get_status = unsafe {
            slot::<unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT>(result.raw(), 3)
        };
        let mut status = 0i32;
        let _ = unsafe { get_status(result.raw(), &mut status) };
        if status < 0 {
            let detail = result_text(result).unwrap_or_else(|| format!("0x{:08x}", status as u32));
            return Err(detail);
        }
        let get_result = unsafe {
            slot::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT>(
                result.raw(),
                4,
            )
        };
        let mut output: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { get_result(result.raw(), &mut output) };
        if hr.0 < 0 || output.is_null() {
            let detail = result_text(result).unwrap_or_else(|| format!("0x{:08x}", hr.0 as u32));
            return Err(detail);
        }
        blob_bytes(&ComPtr(output))
    }

    fn create_blob(
        utils: *mut c_void,
        bytes: &[u8],
        code_page: u32,
    ) -> Result<*mut c_void, HRESULT> {
        let create_blob = unsafe {
            slot::<
                unsafe extern "system" fn(
                    *mut c_void,
                    *const c_void,
                    u32,
                    u32,
                    *mut *mut c_void,
                ) -> HRESULT,
            >(utils, 6)
        };
        let size = u32::try_from(bytes.len()).map_err(|_| HRESULT(0x8007_0005u32 as i32))?;
        let mut blob: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_blob(utils, bytes.as_ptr().cast(), size, code_page, &mut blob) };
        if hr.0 < 0 || blob.is_null() {
            return Err(hr);
        }
        Ok(blob)
    }

    #[repr(C)]
    struct IncludeHandler {
        vtable: *const IncludeVtable,
        utils: *mut c_void,
        base: PathBuf,
        references: Cell<u32>,
    }

    #[repr(C)]
    struct IncludeVtable {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        load_source:
            unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT,
    }

    static INCLUDE_VTABLE: IncludeVtable = IncludeVtable {
        query_interface: include_query_interface,
        add_ref: include_add_ref,
        release: include_release,
        load_source: include_load_source,
    };

    unsafe extern "system" fn include_query_interface(
        this: *mut c_void,
        riid: *const GUID,
        output: *mut *mut c_void,
    ) -> HRESULT {
        if output.is_null() || riid.is_null() {
            return HRESULT(0x8007_0057u32 as i32);
        }
        let iid = unsafe { *riid };
        if iid == IID_IUNKNOWN || iid == IID_DXC_INCLUDE_HANDLER {
            unsafe { *output = this };
            unsafe { include_add_ref(this) };
            HRESULT(0)
        } else {
            unsafe { *output = std::ptr::null_mut() };
            HRESULT(0x8000_4002u32 as i32)
        }
    }

    unsafe extern "system" fn include_add_ref(this: *mut c_void) -> u32 {
        let handler = unsafe { &*(this as *const IncludeHandler) };
        let count = handler.references.get().saturating_add(1);
        handler.references.set(count);
        count
    }

    unsafe extern "system" fn include_release(this: *mut c_void) -> u32 {
        let handler = unsafe { &*(this as *const IncludeHandler) };
        let count = handler.references.get().saturating_sub(1);
        handler.references.set(count);
        count
    }

    unsafe extern "system" fn include_load_source(
        this: *mut c_void,
        filename: *const u16,
        output: *mut *mut c_void,
    ) -> HRESULT {
        if output.is_null() {
            return HRESULT(0x8007_0057u32 as i32);
        }
        unsafe { *output = std::ptr::null_mut() };
        if filename.is_null() {
            return HRESULT(0x8007_0057u32 as i32);
        }
        let handler = unsafe { &*(this as *const IncludeHandler) };
        let mut length = 0usize;
        while unsafe { *filename.add(length) } != 0 {
            length += 1;
        }
        let name = OsString::from_wide(unsafe { std::slice::from_raw_parts(filename, length) });
        let path = PathBuf::from(name);
        let resolved = if path.is_absolute() {
            path
        } else {
            handler.base.join(path)
        };
        let bytes = match std::fs::read(&resolved) {
            Ok(bytes) => bytes,
            Err(error) => {
                let code = error.raw_os_error().unwrap_or(2) as u32;
                return HRESULT(((code & 0xffff) | 0x8007_0000) as i32);
            }
        };
        match create_blob(handler.utils, &bytes, 65001) {
            Ok(blob) => {
                unsafe { *output = blob };
                HRESULT(0)
            }
            Err(hr) => hr,
        }
    }

    pub(super) fn compile(
        source: &str,
        source_path: Option<&Path>,
        profile: &str,
        entry_point: Option<&str>,
        spirv: bool,
    ) -> Result<Vec<u8>, Failure> {
        let compiler = create_instance(CLSID_DXC_COMPILER, IID_DXC_COMPILER3)?;
        let utils = create_instance(CLSID_DXC_UTILS, IID_DXC_UTILS)?;
        let mut arguments: Vec<Vec<u16>> = Vec::new();
        let mut push = |value: &str| {
            arguments.push(wide(value));
        };
        push("-T");
        push(profile);
        if let Some(entry_point) = entry_point {
            push("-E");
            push(entry_point);
        }
        if spirv {
            push("-spirv");
        }
        let pointers: Vec<*const u16> =
            arguments.iter().map(|argument| argument.as_ptr()).collect();
        let base = source_path
            .and_then(Path::parent)
            .filter(|directory| !directory.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let handler = Box::new(IncludeHandler {
            vtable: &INCLUDE_VTABLE,
            utils: utils.raw(),
            base,
            references: Cell::new(1),
        });
        let buffer = DxcBuffer {
            ptr: source.as_ptr().cast(),
            size: source.len(),
            encoding: 65001,
        };
        let compile = unsafe {
            slot::<
                unsafe extern "system" fn(
                    *mut c_void,
                    *const DxcBuffer,
                    *const *const u16,
                    u32,
                    *mut c_void,
                    *const GUID,
                    *mut *mut c_void,
                ) -> HRESULT,
            >(compiler.raw(), 3)
        };
        let count = u32::try_from(pointers.len())
            .map_err(|_| Failure::Failed("DXC argument list is too long".to_owned()))?;
        let mut result: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            compile(
                compiler.raw(),
                &buffer,
                pointers.as_ptr(),
                count,
                std::ptr::addr_of!(*handler).cast_mut().cast(),
                &IID_DXC_RESULT,
                &mut result,
            )
        };
        if result.is_null() {
            return Err(Failure::Failed(format!(
                "HLSL compilation failed: 0x{:08x}",
                hr.0 as u32
            )));
        }
        let result = ComPtr(result);
        let output = result_output(&result)
            .map_err(|detail| Failure::Failed(format!("HLSL compilation failed: {detail}")))?;
        drop(result);
        drop(handler);
        Ok(output)
    }

    pub(super) fn compile_dxbc(
        source: &str,
        source_path: Option<&Path>,
        profile: &str,
        entry_point: &str,
    ) -> Result<Vec<u8>, Error> {
        type CompileFn = unsafe extern "system" fn(
            *const c_void,
            usize,
            *const i8,
            *const ShaderMacro,
            *mut c_void,
            *const i8,
            *const i8,
            u32,
            u32,
            *mut *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT;
        let wide_name = wide(D3D_COMPILER);
        let module = unsafe { LoadLibraryW(PCWSTR(wide_name.as_ptr())) }.map_err(|error| {
            Error::CompilerMissing(format!("LoadLibraryW({D3D_COMPILER}): {error}"))
        })?;
        let entry = unsafe { GetProcAddress(module, PCSTR(c"D3DCompile".as_ptr().cast())) }
            .ok_or_else(|| {
                Error::CompilerMissing(format!("{D3D_COMPILER} does not export D3DCompile"))
            })?;
        let compile: CompileFn = unsafe { std::mem::transmute(entry as *const () as usize) };
        let profile = std::ffi::CString::new(profile)
            .map_err(|_| Error::Compile("shader profile contains a null byte".to_owned()))?;
        let entry_point = std::ffi::CString::new(entry_point)
            .map_err(|_| Error::Compile("shader entry point contains a null byte".to_owned()))?;
        let source_name = source_path
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "shader.hlsl".to_owned());
        let source_name = std::ffi::CString::new(source_name)
            .map_err(|_| Error::Compile("shader source path contains a null byte".to_owned()))?;
        let mut code: *mut c_void = std::ptr::null_mut();
        let mut errors: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            compile(
                source.as_ptr().cast(),
                source.len(),
                source_name.as_ptr(),
                std::ptr::null(),
                std::ptr::dangling_mut::<c_void>(),
                entry_point.as_ptr(),
                profile.as_ptr(),
                0,
                0,
                &mut code,
                &mut errors,
            )
        };
        if !errors.is_null() {
            let blob = Blob(errors);
            if hr.0 < 0 {
                let detail = blob.text();
                return Err(Error::Compile(format!("HLSL compilation failed: {detail}")));
            }
        }
        if hr.0 < 0 || code.is_null() {
            return Err(Error::Compile(format!(
                "HLSL compilation failed: 0x{:08x}",
                hr.0 as u32
            )));
        }
        let blob = Blob(code);
        Ok(blob.bytes())
    }

    struct Blob(*mut c_void);

    impl Drop for Blob {
        fn drop(&mut self) {
            unsafe {
                let release = slot::<unsafe extern "system" fn(*mut c_void) -> u32>(self.0, 2);
                release(self.0);
            }
        }
    }

    impl Blob {
        fn bytes(&self) -> Vec<u8> {
            let get_pointer =
                unsafe { slot::<unsafe extern "system" fn(*mut c_void) -> *mut c_void>(self.0, 3) };
            let get_size =
                unsafe { slot::<unsafe extern "system" fn(*mut c_void) -> usize>(self.0, 4) };
            let pointer = unsafe { get_pointer(self.0) };
            let size = unsafe { get_size(self.0) };
            if pointer.is_null() || size == 0 {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec()
            }
        }

        fn text(&self) -> String {
            String::from_utf8_lossy(&self.bytes()).trim().to_owned()
        }
    }
}
