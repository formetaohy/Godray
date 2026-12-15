use std::ffi::c_void;
use std::mem::size_of;

use lampas_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BARRIER_GROUP, D3D12_BOX, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, ID3D12Device14_Vtbl,
    ID3D12GraphicsCommandList10_Vtbl, ID3D12ShaderCacheSession_Vtbl,
};
use windows::core::{GUID, HRESULT};

pub const IID_DEVICE15: GUID = GUID::from_u128(0x76cff76f_1e9b_4450_8cdc_34f1af788e5b);
pub const IID_DEVICE16: GUID = GUID::from_u128(0xb34a50dd_e102_428f_82a0_82294a27bbe6);
pub const IID_DEVICE17: GUID = GUID::from_u128(0x42f64b44_6264_4a04_b644_34ff8d280c1a);
pub const IID_GRAPHICS_COMMAND_LIST11: GUID =
    GUID::from_u128(0x823aee5b_c932_4b15_b4c4_4a28e7c34dea);
pub const IID_GRAPHICS_COMMAND_LIST12: GUID =
    GUID::from_u128(0x9524ea5e_c1b0_4fe5_a203_a75abc5d8e3a);
pub const IID_SHADER_CACHE_SESSION1: GUID = GUID::from_u128(0x1c5789ff_9203_490f_b971_984acf1eb5fe);
pub const IID_APPLICATION_IDENTITY: GUID = GUID::from_u128(0x82dc6c85_727b_4a8d_9169_db6ce3e975a0);
pub const CLSID_APPLICATION_IDENTITY: GUID =
    GUID::from_u128(0x08d8e1e8_75a6_42a7_bf3a_d05fe529c47c);

pub const DEVICE15_BASE: usize = size_of::<ID3D12Device14_Vtbl>() / 8;
pub const DEVICE16_BASE: usize = DEVICE15_BASE + 11;
pub const DEVICE17_BASE: usize = DEVICE16_BASE + 10;
pub const DEVICE_SLOTS: usize = DEVICE17_BASE + 2;

pub const COMMAND_LIST11_BASE: usize = size_of::<ID3D12GraphicsCommandList10_Vtbl>() / 8;
pub const COMMAND_LIST12_BASE: usize = COMMAND_LIST11_BASE + 2;
pub const COMMAND_LIST_SLOTS: usize = COMMAND_LIST12_BASE + 10;

pub const SHADER_CACHE_SESSION1_SLOTS: usize = size_of::<ID3D12ShaderCacheSession_Vtbl>() / 8 + 4;

pub const DEVICE15_REGISTER_TRIM_NOTIFICATION_CALLBACK: usize = 0;
pub const DEVICE15_UNREGISTER_TRIM_NOTIFICATION_CALLBACK: usize = 1;
pub const DEVICE15_RESOLVE_QUERY_DATA: usize = 10;
pub const DEVICE16_GET_TEXTURE_LAYOUT_COUNT: usize = 0;
pub const DEVICE16_GET_TEXTURE_LAYOUTS: usize = 1;
pub const DEVICE16_GET_RESOURCE_ALLOCATION_INFO4: usize = 4;
pub const DEVICE16_GET_COPYABLE_FOOTPRINTS2: usize = 5;
pub const DEVICE16_GET_ROW_MAJOR_TEXTURE_LAYOUT_INFO: usize = 6;
pub const DEVICE16_CREATE_SHADER_CACHE_SESSION1: usize = 7;
pub const DEVICE16_DELETE_SHADER_CACHE: usize = 8;
pub const DEVICE16_CHECK_FEATURE_SUPPORT1: usize = 9;
pub const DEVICE17_GET_LINEAR_ALGEBRA_MATRIX_CONVERSION_DESTINATION_INFO: usize = 0;
pub const DEVICE17_SET_DEFAULT_PRECOMPILED_SHADER_CACHE_SESSION: usize = 1;

pub const COMMAND_LIST11_WAIT_BARRIER: usize = 0;
pub const COMMAND_LIST11_SIGNAL_BARRIER: usize = 1;
pub const COMMAND_LIST12_COPY_BUFFER_REGIONS: usize = 0;
pub const COMMAND_LIST12_COPY_TEXTURE_REGIONS: usize = 1;
pub const COMMAND_LIST12_COPY_RESOURCES: usize = 2;
pub const COMMAND_LIST12_COPY_TILES_ASYNC: usize = 3;
pub const COMMAND_LIST12_RESOLVE_SUBRESOURCE_REGION_ASYNC: usize = 4;
pub const COMMAND_LIST12_RESOLVE_QUERY_DATA_ASYNC: usize = 5;
pub const COMMAND_LIST12_CLEAR_BOUND_DEPTH_STENCIL_VIEW: usize = 6;
pub const COMMAND_LIST12_CLEAR_BOUND_RENDER_TARGET_VIEWS: usize = 7;
pub const COMMAND_LIST12_CLEAR_TEXTURE_SUBRESOURCES: usize = 8;
pub const COMMAND_LIST12_FILL_BUFFERS: usize = 9;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderCacheSessionMemoryDesc {
    pub identifier: GUID,
    pub flags: u32,
    pub maximum_in_memory_cache_size_bytes: u32,
    pub maximum_in_memory_cache_entries: u32,
    pub version: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderCacheSessionDiskDesc {
    pub identifier: GUID,
    pub flags: u32,
    pub directory: *const u16,
    pub maximum_in_memory_cache_size_bytes: u32,
    pub maximum_in_memory_cache_entries: u32,
    pub maximum_value_file_size_bytes: u64,
    pub version: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderCacheSessionRegisteredDesc {
    pub component_name: *const u16,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheFileDesc {
    pub types: u32,
    pub maximum_size_bytes: u64,
    pub path: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderCacheSessionFileDesc {
    pub descs: *const CacheFileDesc,
    pub num_descs: u32,
    pub flags: u32,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default)]
pub struct ShaderCacheSessionDesc1 {
    pub mode: i32,
    pub reserved: u32,
    pub data: [u64; 7],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ShaderCacheSessionSubobjectDesc {
    pub session: *mut c_void,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ApplicationDesc {
    pub executable: *const u16,
    pub name: *const u16,
    pub version: u64,
    pub engine: *const u16,
    pub engine_version: u64,
}

#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12GetInterface(
        rclsid: *const GUID,
        riid: *const GUID,
        output: *mut *mut c_void,
    ) -> HRESULT;
}

pub unsafe fn get_interface(clsid: &GUID, iid: &GUID, output: *mut *mut c_void) -> HRESULT {
    unsafe { D3D12GetInterface(clsid, iid, output) }
}

pub unsafe fn set_application_identity(
    object: *mut c_void,
    desc: *const ApplicationDesc,
    app_id: &GUID,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const ApplicationDesc,
        *const GUID,
    ) -> HRESULT = unsafe { std::mem::transmute(slot_function(object, 3)) };
    unsafe { function(object, desc, app_id) }
}

unsafe fn read_optional_wide_string(pointer: *const u16, what: &str) -> Result<String, String> {
    if pointer.is_null() {
        return Ok(String::new());
    }
    unsafe { read_wide_string(pointer, what) }
}

pub unsafe fn application_desc_from_windows(
    desc: *const ApplicationDesc,
    app_id: *const GUID,
) -> Result<md::ApplicationIdentity, String> {
    if desc.is_null() {
        return Err("Direct3D 12 application descriptor is null".to_owned());
    }
    if app_id.is_null() {
        return Err("Direct3D 12 application identity id is null".to_owned());
    }
    let desc = unsafe { &*desc };
    let app_id = unsafe { *app_id };
    Ok(md::ApplicationIdentity {
        executable: unsafe {
            read_optional_wide_string(desc.executable, "application executable")
        }?,
        name: unsafe { read_optional_wide_string(desc.name, "application name") }?,
        version: desc.version,
        engine: unsafe { read_optional_wide_string(desc.engine, "application engine") }?,
        engine_version: desc.engine_version,
        app_id: guid_bytes(app_id),
    })
}

pub struct BuiltApplicationDesc {
    desc: ApplicationDesc,
    _strings: Vec<Box<[u16]>>,
}

impl BuiltApplicationDesc {
    pub fn build(model: &md::ApplicationIdentity) -> Self {
        let mut strings: Vec<Box<[u16]>> = Vec::new();
        fn alloc_wide(strings: &mut Vec<Box<[u16]>>, value: &str) -> *const u16 {
            let mut units = value.encode_utf16().collect::<Vec<u16>>();
            units.push(0);
            let boxed = units.into_boxed_slice();
            let pointer = boxed.as_ptr();
            strings.push(boxed);
            pointer
        }
        let executable = alloc_wide(&mut strings, &model.executable);
        let name = alloc_wide(&mut strings, &model.name);
        let engine = alloc_wide(&mut strings, &model.engine);
        Self {
            desc: ApplicationDesc {
                executable,
                name,
                version: model.version,
                engine,
                engine_version: model.engine_version,
            },
            _strings: strings,
        }
    }

    pub fn desc(&self) -> *const ApplicationDesc {
        &self.desc
    }

    pub fn app_id(&self, model: &md::ApplicationIdentity) -> GUID {
        guid_from_bytes(model.app_id)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TextureCopyRegion {
    pub destination_x: u32,
    pub destination_y: u32,
    pub destination_z: u32,
    pub source_box: *const D3D12_BOX,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TextureTextureCopyDesc {
    pub destination: *mut c_void,
    pub destination_subresource: u32,
    pub source: *mut c_void,
    pub source_subresource: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BufferTextureCopyDesc {
    pub buffer: *mut c_void,
    pub texture: *mut c_void,
    pub subresource: u32,
    pub placed_footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union TextureCopyData {
    pub texture_to_texture: TextureTextureCopyDesc,
    pub buffer_texture: BufferTextureCopyDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextureCopyDesc {
    pub kind: i32,
    pub num_regions: u32,
    pub copy_regions: *const TextureCopyRegion,
    pub data: TextureCopyData,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClearData {
    pub bytes: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClearTextureDesc {
    pub texture: *mut c_void,
    pub subresource_index: u32,
    pub clear_value: ClearData,
    pub format: u32,
    pub region: *const D3D12_BOX,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FillBufferDesc {
    pub buffer: *mut c_void,
    pub offset: u64,
    pub fill_value: ClearData,
    pub format: u32,
    pub raw_pattern_size_in_bytes: u32,
    pub repeat_count: u32,
}

const _: () = {
    assert!(size_of::<ShaderCacheSessionDesc1>() == 64);
    assert!(size_of::<ShaderCacheSessionSubobjectDesc>() == 16);
    assert!(size_of::<TextureCopyRegion>() == 24);
    assert!(size_of::<TextureCopyDesc>() == 72);
    assert!(size_of::<ClearTextureDesc>() == 40);
    assert!(size_of::<FillBufferDesc>() == 48);
};

unsafe fn slot_vtable(raw: *mut c_void) -> *const usize {
    unsafe { *(raw as *const *const usize) }
}

unsafe fn slot_function(raw: *mut c_void, slot: usize) -> usize {
    unsafe { *slot_vtable(raw).add(slot) }
}

pub unsafe fn query_interface(raw: *mut c_void, iid: &GUID) -> Option<*mut c_void> {
    let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(slot_function(raw, 0)) };
    let mut output: *mut c_void = std::ptr::null_mut();
    let result = unsafe { query(raw, iid, &mut output) };
    if result.0 < 0 || output.is_null() {
        None
    } else {
        Some(output)
    }
}

pub unsafe fn release(raw: *mut c_void) {
    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(slot_function(raw, 2)) };
    unsafe { release(raw) };
}

pub unsafe fn supports_interface(raw: *mut c_void, iid: &GUID) -> bool {
    let Some(object) = (unsafe { query_interface(raw, iid) }) else {
        return false;
    };
    unsafe { release(object) };
    true
}

pub unsafe fn create_shader_cache_session1(
    device: *mut c_void,
    desc: *const ShaderCacheSessionDesc1,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const ShaderCacheSessionDesc1,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE16_BASE + DEVICE16_CREATE_SHADER_CACHE_SESSION1,
        ))
    };
    unsafe { function(device, desc, riid, output) }
}

pub unsafe fn set_default_precompiled_shader_cache_session(
    device: *mut c_void,
    session: *mut c_void,
    flags: u32,
) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE17_BASE + DEVICE17_SET_DEFAULT_PRECOMPILED_SHADER_CACHE_SESSION,
        ))
    };
    unsafe { function(device, session, flags) }
}

pub unsafe fn wait_barrier(
    list: *mut c_void,
    groups: *const D3D12_BARRIER_GROUP,
    group_count: u32,
    fences: *const *mut c_void,
    fence_count: u32,
    values: *const u64,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const D3D12_BARRIER_GROUP,
        u32,
        *const *mut c_void,
        *const u64,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST11_BASE + COMMAND_LIST11_WAIT_BARRIER,
        ))
    };
    unsafe { function(list, group_count, groups, fence_count, fences, values) };
}

pub unsafe fn signal_barrier(
    list: *mut c_void,
    groups: *const D3D12_BARRIER_GROUP,
    group_count: u32,
    fence: *mut c_void,
    value: u64,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const D3D12_BARRIER_GROUP,
        *mut c_void,
        u64,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST11_BASE + COMMAND_LIST11_SIGNAL_BARRIER,
        ))
    };
    unsafe { function(list, group_count, groups, fence, value) };
}

pub unsafe fn copy_buffer_regions(
    list: *mut c_void,
    count: u32,
    destinations: *const *mut c_void,
    destination_offsets: *const u64,
    sources: *const *mut c_void,
    source_offsets: *const u64,
    sizes: *const u64,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const *mut c_void,
        *const u64,
        *const *mut c_void,
        *const u64,
        *const u64,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_COPY_BUFFER_REGIONS,
        ))
    };
    unsafe {
        function(
            list,
            count,
            destinations,
            destination_offsets,
            sources,
            source_offsets,
            sizes,
        )
    };
}

pub unsafe fn copy_texture_regions(list: *mut c_void, count: u32, descs: *const TextureCopyDesc) {
    let function: unsafe extern "system" fn(*mut c_void, u32, *const TextureCopyDesc) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_COPY_TEXTURE_REGIONS,
        ))
    };
    unsafe { function(list, count, descs) };
}

pub unsafe fn copy_resources(
    list: *mut c_void,
    count: u32,
    destinations: *const *mut c_void,
    sources: *const *mut c_void,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const *mut c_void,
        *const *mut c_void,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_COPY_RESOURCES,
        ))
    };
    unsafe { function(list, count, destinations, sources) };
}

pub unsafe fn copy_tiles_async(
    list: *mut c_void,
    resource: *mut c_void,
    coordinate: *const windows::Win32::Graphics::Direct3D12::D3D12_TILED_RESOURCE_COORDINATE,
    region: *const windows::Win32::Graphics::Direct3D12::D3D12_TILE_REGION_SIZE,
    buffer: *mut c_void,
    buffer_offset: u64,
    flags: i32,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const windows::Win32::Graphics::Direct3D12::D3D12_TILED_RESOURCE_COORDINATE,
        *const windows::Win32::Graphics::Direct3D12::D3D12_TILE_REGION_SIZE,
        *mut c_void,
        u64,
        i32,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_COPY_TILES_ASYNC,
        ))
    };
    unsafe {
        function(
            list,
            resource,
            coordinate,
            region,
            buffer,
            buffer_offset,
            flags,
        )
    };
}

pub unsafe fn resolve_subresource_region_async(
    list: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    destination_x: u32,
    destination_y: u32,
    source: *mut c_void,
    source_subresource: u32,
    source_rect: *const windows::Win32::Foundation::RECT,
    format: i32,
    resolve_mode: i32,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u32,
        u32,
        u32,
        *mut c_void,
        u32,
        *const windows::Win32::Foundation::RECT,
        i32,
        i32,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_RESOLVE_SUBRESOURCE_REGION_ASYNC,
        ))
    };
    unsafe {
        function(
            list,
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            source,
            source_subresource,
            source_rect,
            format,
            resolve_mode,
        )
    };
}

pub unsafe fn resolve_query_data_async(
    list: *mut c_void,
    heap: *mut c_void,
    query_type: i32,
    start_index: u32,
    query_count: u32,
    destination: *mut c_void,
    destination_offset: u64,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        i32,
        u32,
        u32,
        *mut c_void,
        u64,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_RESOLVE_QUERY_DATA_ASYNC,
        ))
    };
    unsafe {
        function(
            list,
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        )
    };
}

pub unsafe fn clear_bound_depth_stencil_view(
    list: *mut c_void,
    flags: i32,
    depth: f32,
    stencil: u8,
    regions: *const D3D12_BOX,
    count: u32,
) {
    let function: unsafe extern "system" fn(*mut c_void, i32, f32, u8, u32, *const D3D12_BOX) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_CLEAR_BOUND_DEPTH_STENCIL_VIEW,
        ))
    };
    unsafe { function(list, flags, depth, stencil, count, regions) };
}

pub unsafe fn clear_bound_render_target_views(
    list: *mut c_void,
    mask: u32,
    clear_values: *const ClearData,
    region_counts: *const u32,
    regions: *const *const D3D12_BOX,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const ClearData,
        *const u32,
        *const *const D3D12_BOX,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_CLEAR_BOUND_RENDER_TARGET_VIEWS,
        ))
    };
    unsafe { function(list, mask, clear_values, region_counts, regions) };
}

pub unsafe fn clear_texture_subresources(
    list: *mut c_void,
    count: u32,
    descs: *const ClearTextureDesc,
) {
    let function: unsafe extern "system" fn(*mut c_void, u32, *const ClearTextureDesc) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_CLEAR_TEXTURE_SUBRESOURCES,
        ))
    };
    unsafe { function(list, count, descs) };
}

pub unsafe fn fill_buffers(list: *mut c_void, count: u32, descs: *const FillBufferDesc) {
    let function: unsafe extern "system" fn(*mut c_void, u32, *const FillBufferDesc) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST12_BASE + COMMAND_LIST12_FILL_BUFFERS,
        ))
    };
    unsafe { function(list, count, descs) };
}

fn guid_bytes(guid: GUID) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    unsafe {
        std::ptr::copy_nonoverlapping(
            std::ptr::from_ref(&guid).cast::<u8>(),
            bytes.as_mut_ptr(),
            16,
        );
    }
    bytes
}

fn guid_from_bytes(bytes: [u8; 16]) -> GUID {
    let mut guid = GUID::default();
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            std::ptr::from_mut(&mut guid).cast::<u8>(),
            16,
        );
    }
    guid
}

unsafe fn read_wide_string(pointer: *const u16, what: &str) -> Result<String, String> {
    if pointer.is_null() {
        return Err(format!("Direct3D 12 {what} is null"));
    }
    let mut length = 0usize;
    unsafe {
        while *pointer.add(length) != 0 {
            length += 1;
        }
        String::from_utf16(std::slice::from_raw_parts(pointer, length))
            .map_err(|_| format!("Direct3D 12 {what} is not valid UTF-16"))
    }
}

unsafe fn read_clear_data(value: ClearData) -> [u8; 16] {
    value.bytes
}

pub unsafe fn session_desc_from_windows(
    desc: *const ShaderCacheSessionDesc1,
) -> Result<md::ShaderCacheSessionDesc, String> {
    if desc.is_null() {
        return Err("Direct3D 12 ShaderCacheSessionDesc1 pointer is null".to_owned());
    }
    let desc = unsafe { &*desc };
    match desc.mode {
        0 => {
            let value = unsafe {
                desc.data
                    .as_ptr()
                    .cast::<ShaderCacheSessionMemoryDesc>()
                    .read()
            };
            Ok(md::ShaderCacheSessionDesc::Memory {
                identifier: guid_bytes(value.identifier),
                flags: value.flags,
                maximum_in_memory_cache_size_bytes: value.maximum_in_memory_cache_size_bytes,
                maximum_in_memory_cache_entries: value.maximum_in_memory_cache_entries,
                version: value.version,
            })
        }
        1 => {
            let value = unsafe {
                desc.data
                    .as_ptr()
                    .cast::<ShaderCacheSessionDiskDesc>()
                    .read()
            };
            Ok(md::ShaderCacheSessionDesc::Disk {
                identifier: guid_bytes(value.identifier),
                flags: value.flags,
                directory: unsafe { read_wide_string(value.directory, "shader cache directory") }?,
                maximum_in_memory_cache_size_bytes: value.maximum_in_memory_cache_size_bytes,
                maximum_in_memory_cache_entries: value.maximum_in_memory_cache_entries,
                maximum_value_file_size_bytes: value.maximum_value_file_size_bytes,
                version: value.version,
            })
        }
        2 => {
            let value = unsafe {
                desc.data
                    .as_ptr()
                    .cast::<ShaderCacheSessionFileDesc>()
                    .read()
            };
            let mut files = Vec::with_capacity(value.num_descs as usize);
            if value.num_descs != 0 {
                if value.descs.is_null() {
                    return Err("Direct3D 12 shader cache file descriptors are null".to_owned());
                }
                for entry in
                    unsafe { std::slice::from_raw_parts(value.descs, value.num_descs as usize) }
                {
                    files.push(md::ShaderCacheFileDesc {
                        types: entry.types,
                        maximum_size_bytes: entry.maximum_size_bytes,
                        path: unsafe { read_wide_string(entry.path, "shader cache file path") }?,
                    });
                }
            }
            Ok(md::ShaderCacheSessionDesc::File {
                files,
                flags: value.flags,
            })
        }
        3 => {
            let value = unsafe {
                desc.data
                    .as_ptr()
                    .cast::<ShaderCacheSessionRegisteredDesc>()
                    .read()
            };
            Ok(md::ShaderCacheSessionDesc::Registered {
                component_name: unsafe {
                    read_wide_string(value.component_name, "shader cache component name")
                }?,
                flags: value.flags,
            })
        }
        value => Err(format!(
            "Direct3D 12 ShaderCacheSessionDesc1 mode {value} is not supported"
        )),
    }
}

pub struct BuiltSessionDesc1 {
    desc: ShaderCacheSessionDesc1,
    _strings: Vec<Box<[u16]>>,
    _files: Vec<CacheFileDesc>,
}

impl BuiltSessionDesc1 {
    pub fn build(model: &md::ShaderCacheSessionDesc) -> Self {
        let mut strings: Vec<Box<[u16]>> = Vec::new();
        let mut desc = ShaderCacheSessionDesc1::default();
        fn alloc_wide(strings: &mut Vec<Box<[u16]>>, value: &str) -> *const u16 {
            let mut units = value.encode_utf16().collect::<Vec<u16>>();
            units.push(0);
            let boxed = units.into_boxed_slice();
            let pointer = boxed.as_ptr();
            strings.push(boxed);
            pointer
        }
        let mut files = Vec::new();
        match model {
            md::ShaderCacheSessionDesc::Memory {
                identifier,
                flags,
                maximum_in_memory_cache_size_bytes,
                maximum_in_memory_cache_entries,
                version,
            } => {
                desc.mode = 0;
                let value = ShaderCacheSessionMemoryDesc {
                    identifier: guid_from_bytes(*identifier),
                    flags: *flags,
                    maximum_in_memory_cache_size_bytes: *maximum_in_memory_cache_size_bytes,
                    maximum_in_memory_cache_entries: *maximum_in_memory_cache_entries,
                    version: *version,
                };
                unsafe {
                    desc.data
                        .as_mut_ptr()
                        .cast::<ShaderCacheSessionMemoryDesc>()
                        .write(value)
                };
            }
            md::ShaderCacheSessionDesc::Disk {
                identifier,
                flags,
                directory,
                maximum_in_memory_cache_size_bytes,
                maximum_in_memory_cache_entries,
                maximum_value_file_size_bytes,
                version,
            } => {
                desc.mode = 1;
                let directory = alloc_wide(&mut strings, directory);
                let value = ShaderCacheSessionDiskDesc {
                    identifier: guid_from_bytes(*identifier),
                    flags: *flags,
                    directory,
                    maximum_in_memory_cache_size_bytes: *maximum_in_memory_cache_size_bytes,
                    maximum_in_memory_cache_entries: *maximum_in_memory_cache_entries,
                    maximum_value_file_size_bytes: *maximum_value_file_size_bytes,
                    version: *version,
                };
                unsafe {
                    desc.data
                        .as_mut_ptr()
                        .cast::<ShaderCacheSessionDiskDesc>()
                        .write(value)
                };
            }
            md::ShaderCacheSessionDesc::File {
                files: entries,
                flags,
            } => {
                desc.mode = 2;
                for entry in entries {
                    let path = alloc_wide(&mut strings, &entry.path);
                    files.push(CacheFileDesc {
                        types: entry.types,
                        maximum_size_bytes: entry.maximum_size_bytes,
                        path,
                    });
                }
                let pointer = if files.is_empty() {
                    std::ptr::null()
                } else {
                    files.as_ptr()
                };
                let value = ShaderCacheSessionFileDesc {
                    descs: pointer,
                    num_descs: files.len() as u32,
                    flags: *flags,
                };
                unsafe {
                    desc.data
                        .as_mut_ptr()
                        .cast::<ShaderCacheSessionFileDesc>()
                        .write(value)
                };
            }
            md::ShaderCacheSessionDesc::Registered {
                component_name,
                flags,
            } => {
                desc.mode = 3;
                let component_name = alloc_wide(&mut strings, component_name);
                let value = ShaderCacheSessionRegisteredDesc {
                    component_name,
                    flags: *flags,
                };
                unsafe {
                    desc.data
                        .as_mut_ptr()
                        .cast::<ShaderCacheSessionRegisteredDesc>()
                        .write(value)
                };
            }
        }
        Self {
            desc,
            _strings: strings,
            _files: files,
        }
    }

    pub fn desc(&self) -> &ShaderCacheSessionDesc1 {
        &self.desc
    }
}

pub fn clear_data_from_model(value: [u8; 16]) -> ClearData {
    ClearData { bytes: value }
}

pub fn clear_data_from_windows(value: ClearData) -> [u8; 16] {
    unsafe { read_clear_data(value) }
}
