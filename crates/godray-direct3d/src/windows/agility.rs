use std::ffi::c_void;
use std::mem::{align_of, size_of};

use godray_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BARRIER_LAYOUT, D3D12_BOX, D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
    D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, D3D12_CLEAR_VALUE,
    D3D12_CONSTANT_BUFFER_VIEW_DESC, D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_DEPTH_STENCIL_VIEW_DESC,
    D3D12_ELEMENTS_LAYOUT, D3D12_EXPORT_DESC, D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
    D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES, D3D12_PIPELINE_STATE_STREAM_DESC,
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_QUERY_HEAP_DESC, D3D12_QUERY_TYPE,
    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS,
    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE, D3D12_RAYTRACING_GEOMETRY_AABBS_DESC,
    D3D12_RAYTRACING_GEOMETRY_DESC, D3D12_RAYTRACING_GEOMETRY_FLAGS,
    D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC, D3D12_RAYTRACING_GEOMETRY_TYPE,
    D3D12_RENDER_TARGET_VIEW_DESC, D3D12_RESOURCE_DESC, D3D12_SAMPLER_DESC2,
    D3D12_SHADER_RESOURCE_VIEW_DESC, D3D12_STATE_OBJECT_DESC, D3D12_UNORDERED_ACCESS_VIEW_DESC,
    ID3D12Device14_Vtbl, ID3D12GraphicsCommandList10_Vtbl, ID3D12PipelineState_Vtbl,
    ID3D12Resource2_Vtbl, ID3D12RootSignature_Vtbl, ID3D12ShaderCacheSession_Vtbl,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::{GUID, HRESULT, PCWSTR};

pub const IID_DEVICE15: GUID = GUID::from_u128(0x76cff76f_1e9b_4450_8cdc_34f1af788e5b);
pub const IID_DEVICE16: GUID = GUID::from_u128(0xb34a50dd_e102_428f_82a0_82294a27bbe6);
pub const IID_DEVICE17: GUID = GUID::from_u128(0x42f64b44_6264_4a04_b644_34ff8d280c1a);
pub const IID_DEVICE_TOOLS2: GUID = GUID::from_u128(0x0edb4324_20a7_45ed_8016_c317a073be33);
pub const IID_DEVICE_DUMP_FILE: GUID = GUID::from_u128(0xdb82bfed_784d_40ea_aebf_08bcd7f0a9e4);
pub const IID_ROOT_SIGNATURE1: GUID = GUID::from_u128(0xc390bd7d_9142_4a95_b072_6d3439ade5c4);
pub const IID_PIPELINE_STATE1: GUID = GUID::from_u128(0x5646804c_9638_48f7_9182_b3ee5a6b60fb);
pub const IID_STATE_OBJECT_PROPERTIES2: GUID =
    GUID::from_u128(0xd5e82917_f0f1_44cf_ae5e_ce222dd0b884);
pub const IID_GRAPHICS_COMMAND_LIST11: GUID =
    GUID::from_u128(0x823aee5b_c932_4b15_b4c4_4a28e7c34dea);
pub const IID_GRAPHICS_COMMAND_LIST12: GUID =
    GUID::from_u128(0x9524ea5e_c1b0_4fe5_a203_a75abc5d8e3a);
pub const IID_GRAPHICS_COMMAND_LIST13: GUID =
    GUID::from_u128(0x6d12206e_d404_44f7_9d86_5495f87c6f3f);
pub const IID_SHADER_CACHE_SESSION1: GUID = GUID::from_u128(0x1c5789ff_9203_490f_b971_984acf1eb5fe);
pub const IID_RESOURCE3: GUID = GUID::from_u128(0xb5e58a68_46f3_4ece_a278_2246c1eb4093);
pub const IID_APPLICATION_IDENTITY: GUID = GUID::from_u128(0x82dc6c85_727b_4a8d_9169_db6ce3e975a0);
pub const CLSID_APPLICATION_IDENTITY: GUID =
    GUID::from_u128(0x08d8e1e8_75a6_42a7_bf3a_d05fe529c47c);
pub const CLSID_STATE_OBJECT_FACTORY: GUID =
    GUID::from_u128(0x54e1c9f3_1303_4112_bf8e_7bf2bb606a73);
pub const IID_STATE_OBJECT_DATABASE_FACTORY: GUID =
    GUID::from_u128(0xf5b066f0_648a_4611_bd41_27fd0948b9eb);
pub const IID_STATE_OBJECT_DATABASE_FACTORY1: GUID =
    GUID::from_u128(0x68a6585d_0ac7_4fa4_ba33_e3bd442f2833);
pub const IID_STATE_OBJECT_DATABASE: GUID = GUID::from_u128(0xc56060b7_b5fc_4135_98e0_a1e9997eace0);
pub const IID_STATE_OBJECT_DATABASE1: GUID =
    GUID::from_u128(0xc700e43f_47a6_4ec6_ad83_f275400231af);
pub const CLSID_STATE_OBJECT_DATABASE_CAPTURE: GUID =
    GUID::from_u128(0x2b6c3e2f_eb8e_4db9_8cf4_1e047e671b7f);
pub const IID_STATE_OBJECT_DATABASE_CAPTURE: GUID =
    GUID::from_u128(0xd67447bc_4d6c_4ca5_a2a8_deeea4c145c4);
pub const CLSID_SDK_CONFIGURATION: GUID =
    GUID::from_u128(0x7cda_6aca_a03e_49c8_9458_0334_d20e_07ce);
pub const IID_SDK_CONFIGURATION1: GUID = GUID::from_u128(0x8aaf_9303_ad25_48b9_9a57_d9c3_7e00_9d9f);
pub const IID_DEVICE_FACTORY: GUID = GUID::from_u128(0x61f3_07d3_d34e_4e7c_8374_3ba4_de23_cccb);
pub const IID_DEVICE_CONFIGURATION: GUID =
    GUID::from_u128(0x78db_f87b_f766_422b_a61c_c8c4_46bd_b9ad);
pub const IID_DEVICE_CONFIGURATION1: GUID =
    GUID::from_u128(0xed34_2442_6343_4e16_bb82_a3a5_7787_4e56);
pub const CLSID_DEVICE_FACTORY: GUID = GUID::from_u128(0x1148_63bf_c386_4aee_b39d_8f0b_bb06_2955);
pub const CLSID_DEBUG: GUID = GUID::from_u128(0xf2352aeb_dd84_49fe_b97b_a9dcfdcc1b4f);
pub const IID_DEBUG: GUID = GUID::from_u128(0x344488b7_6846_474b_b989_f027448245e0);
pub const IID_DEBUG1: GUID = GUID::from_u128(0xaffaa4ca_63fe_4d8e_b8ad_159000af4304);
pub const IID_DEBUG2: GUID = GUID::from_u128(0x93a665c4_a3b2_4e5d_b692_a26ae14e3374);
pub const IID_DEBUG3: GUID = GUID::from_u128(0x5cf4e58f_f671_4ff1_a542_3686e3d153d1);
pub const IID_DEBUG4: GUID = GUID::from_u128(0x014b816e_9ec5_4a2f_a845_ffbe441ce13a);
pub const IID_DEBUG5: GUID = GUID::from_u128(0x548d6b12_09fa_40e0_9069_5dcd589a52c9);
pub const IID_DEBUG6: GUID = GUID::from_u128(0x82a816d6_5d01_4157_97d0_4975463fd1ed);
pub const IID_DEBUG7: GUID = GUID::from_u128(0x31d409f9_22b4_409d_9c44_f72da8a2ba61);
pub const DEBUG_INTERFACES: [GUID; 8] = [
    IID_DEBUG, IID_DEBUG1, IID_DEBUG2, IID_DEBUG3, IID_DEBUG4, IID_DEBUG5, IID_DEBUG6, IID_DEBUG7,
];

pub const DEVICE15_BASE: usize = size_of::<ID3D12Device14_Vtbl>() / 8;
pub const DEVICE16_BASE: usize = DEVICE15_BASE + 11;
pub const DEVICE17_BASE: usize = DEVICE16_BASE + 10;
pub const DEVICE_SLOTS: usize = DEVICE17_BASE + 2;

pub const COMMAND_LIST11_BASE: usize = size_of::<ID3D12GraphicsCommandList10_Vtbl>() / 8;
pub const COMMAND_LIST12_BASE: usize = COMMAND_LIST11_BASE + 2;
pub const COMMAND_LIST13_BASE: usize = COMMAND_LIST12_BASE + 10;
pub const COMMAND_LIST_SLOTS: usize = COMMAND_LIST13_BASE + 1;

pub const SHADER_CACHE_SESSION1_SLOTS: usize = size_of::<ID3D12ShaderCacheSession_Vtbl>() / 8 + 4;
pub const RESOURCE3_BASE: usize = size_of::<ID3D12Resource2_Vtbl>() / 8;
pub const RESOURCE_SLOTS: usize = RESOURCE3_BASE + 3;
pub const ROOT_SIGNATURE_SLOTS: usize = size_of::<ID3D12RootSignature_Vtbl>() / 8;
pub const ROOT_SIGNATURE1_SLOTS: usize = ROOT_SIGNATURE_SLOTS + 2;
pub const PIPELINE_STATE_SLOTS: usize = size_of::<ID3D12PipelineState_Vtbl>() / 8;
pub const PIPELINE_STATE1_SLOTS: usize = PIPELINE_STATE_SLOTS + 1;
pub const STATE_OBJECT_PROPERTIES2_SLOTS: usize = 10;
pub const DEVICE_TOOLS_SLOTS: usize = 8;
pub const DEVICE_DUMP_FILE_SLOTS: usize = 8;
pub const DEBUG7_SLOTS: usize = 11;

pub const DEVICE15_REGISTER_TRIM_NOTIFICATION_CALLBACK: usize = 0;
pub const DEVICE15_UNREGISTER_TRIM_NOTIFICATION_CALLBACK: usize = 1;
pub const DEVICE15_TRY_CREATE_SHADER_RESOURCE_VIEW: usize = 2;
pub const DEVICE15_TRY_CREATE_UNORDERED_ACCESS_VIEW: usize = 3;
pub const DEVICE15_TRY_CREATE_CONSTANT_BUFFER_VIEW: usize = 4;
pub const DEVICE15_TRY_CREATE_SAMPLER2: usize = 5;
pub const DEVICE15_TRY_CREATE_RENDER_TARGET_VIEW: usize = 6;
pub const DEVICE15_TRY_CREATE_DEPTH_STENCIL_VIEW: usize = 7;
pub const DEVICE15_TRY_CREATE_SAMPLER_FEEDBACK_UNORDERED_ACCESS_VIEW: usize = 8;
pub const DEVICE15_CREATE_QUERY_HEAP1: usize = 9;
pub const DEVICE15_RESOLVE_QUERY_DATA: usize = 10;
pub const DEVICE16_GET_TEXTURE_LAYOUT_COUNT: usize = 0;
pub const DEVICE16_GET_TEXTURE_LAYOUTS: usize = 1;
pub const DEVICE16_CREATE_COMMITTED_RESOURCE4: usize = 2;
pub const DEVICE16_CREATE_PLACED_RESOURCE3: usize = 3;
pub const DEVICE16_GET_RESOURCE_ALLOCATION_INFO4: usize = 4;
pub const DEVICE16_GET_COPYABLE_FOOTPRINTS2: usize = 5;
pub const DEVICE16_GET_ROW_MAJOR_TEXTURE_LAYOUT_INFO: usize = 6;
pub const DEVICE16_CREATE_SHADER_CACHE_SESSION1: usize = 7;
pub const DEVICE16_DELETE_SHADER_CACHE: usize = 8;
pub const DEVICE16_CHECK_FEATURE_SUPPORT1: usize = 9;
pub const DEVICE17_GET_LINEAR_ALGEBRA_MATRIX_CONVERSION_DESTINATION_INFO: usize = 0;
pub const DEVICE17_SET_DEFAULT_PRECOMPILED_SHADER_CACHE_SESSION: usize = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Options22FeatureData {
    pub shader_execution_reordering_actually_reorders: i32,
    pub create_byte_offset_views_supported: i32,
    pub max_1d_dispatch_size: u32,
    pub max_1d_dispatch_mesh_size: u32,
}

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
pub const COMMAND_LIST13_CONVERT_LINEAR_ALGEBRA_MATRIX: usize = 0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinearAlgebraMatrixConversionDestInfo {
    pub dest_size: u32,
    pub dest_layout: u32,
    pub dest_stride: u32,
    pub num_rows: u32,
    pub num_columns: u32,
    pub dest_data_type: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinearAlgebraMatrixConversionSrcInfo {
    pub src_size: u32,
    pub src_data_type: u32,
    pub src_layout: u32,
    pub src_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinearAlgebraMatrixConversionData {
    pub dest_va: u64,
    pub src_va: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinearAlgebraMatrixConversionInfo {
    pub dest_info: LinearAlgebraMatrixConversionDestInfo,
    pub src_info: LinearAlgebraMatrixConversionSrcInfo,
    pub data: LinearAlgebraMatrixConversionData,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MipRegion {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ResourceDesc2 {
    pub dimension: i32,
    pub alignment: u64,
    pub width: u64,
    pub height: u32,
    pub depth_or_array_size: u16,
    pub mip_levels: u16,
    pub format: i32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: i32,
    pub flags: i32,
    pub sampler_feedback_mip_region: MipRegion,
    pub layout_guid: GUID,
}

pub fn resource_desc2_from_windows(desc: &D3D12_RESOURCE_DESC) -> ResourceDesc2 {
    ResourceDesc2 {
        dimension: desc.Dimension.0,
        alignment: desc.Alignment,
        width: desc.Width,
        height: desc.Height,
        depth_or_array_size: desc.DepthOrArraySize,
        mip_levels: desc.MipLevels,
        format: desc.Format.0,
        sample_count: desc.SampleDesc.Count,
        sample_quality: desc.SampleDesc.Quality,
        layout: desc.Layout.0,
        flags: desc.Flags.0,
        sampler_feedback_mip_region: MipRegion::default(),
        layout_guid: GUID::default(),
    }
}

pub fn resource_desc2_to_windows(desc: &ResourceDesc2) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DIMENSION(desc.dimension),
        Alignment: desc.alignment,
        Width: desc.width,
        Height: desc.height,
        DepthOrArraySize: desc.depth_or_array_size,
        MipLevels: desc.mip_levels,
        Format: DXGI_FORMAT(desc.format),
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: desc.sample_count,
            Quality: desc.sample_quality,
        },
        Layout: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_LAYOUT(desc.layout),
        Flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS(desc.flags),
    }
}

pub fn guid_to_model(guid: GUID) -> [u8; 16] {
    guid_bytes(guid)
}

pub fn guid_from_model(bytes: [u8; 16]) -> GUID {
    guid_from_bytes(bytes)
}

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

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateObjectDatabaseDesc {
    pub flags: i32,
    pub journal_mode: i32,
    pub busy_timeout_ms: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DatabaseGroupKey {
    pub key: *const c_void,
    pub key_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ExistingCollectionByKeyDesc {
    pub key: *const c_void,
    pub key_size: u32,
    pub num_exports: u32,
    pub exports: *const D3D12_EXPORT_DESC,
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
    if *clsid != CLSID_SDK_CONFIGURATION
        && let Some(function) = crate::windows::runtime::selected_get_interface()
    {
        return unsafe { function(clsid, iid, output) };
    }
    unsafe { D3D12GetInterface(clsid, iid, output) }
}

pub struct DeviceFactory {
    raw: *mut c_void,
}

impl DeviceFactory {
    pub fn create(sdk_version: u32, sdk_path: &str) -> Result<Self, String> {
        let path = std::ffi::CString::new(sdk_path)
            .map_err(|_| "Direct3D 12 SDK runtime path contains a null byte".to_owned())?;
        let mut config: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            get_interface(
                &CLSID_SDK_CONFIGURATION,
                &IID_SDK_CONFIGURATION1,
                &mut config,
            )
        };
        if result.0 < 0 || config.is_null() {
            return Err(format!(
                "D3D12GetInterface for ID3D12SDKConfiguration1 failed: 0x{:08x}",
                result.0
            ));
        }
        let create: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const std::ffi::c_char,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(config, 4)) };
        let mut factory: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            create(
                config,
                sdk_version,
                path.as_ptr(),
                &IID_DEVICE_FACTORY,
                &mut factory,
            )
        };
        unsafe { release(config) };
        if result.0 < 0 || factory.is_null() {
            return Err(format!(
                "CreateDeviceFactory for Direct3D 12 SDK version {sdk_version} at {sdk_path:?} failed: 0x{:08x}",
                result.0
            ));
        }
        Ok(Self { raw: factory })
    }

    pub fn get_configuration_interface(
        &self,
        clsid: &GUID,
        iid: &GUID,
    ) -> Result<*mut c_void, String> {
        let function: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 7)) };
        let mut output: *mut c_void = std::ptr::null_mut();
        let result = unsafe { function(self.raw, clsid, iid, &mut output) };
        if result.0 < 0 || output.is_null() {
            return Err(format!(
                "ID3D12DeviceFactory::GetConfigurationInterface failed: 0x{:08x}",
                result.0
            ));
        }
        Ok(output)
    }

    pub unsafe fn create_device(
        &self,
        adapter: *mut c_void,
        feature_level: i32,
        iid: &GUID,
        output: *mut *mut c_void,
    ) -> HRESULT {
        let function: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            i32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 9)) };
        unsafe { function(self.raw, adapter, feature_level, iid, output) }
    }
}

impl Drop for DeviceFactory {
    fn drop(&mut self) {
        unsafe { release(self.raw) };
    }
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

unsafe fn application_fields_from_windows(
    desc: &ApplicationDesc,
) -> Result<(String, String, u64, String, u64), String> {
    Ok((
        unsafe { read_optional_wide_string(desc.executable, "application executable") }?,
        unsafe { read_optional_wide_string(desc.name, "application name") }?,
        desc.version,
        unsafe { read_optional_wide_string(desc.engine, "application engine") }?,
        desc.engine_version,
    ))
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
    let (executable, name, version, engine, engine_version) =
        unsafe { application_fields_from_windows(desc) }?;
    Ok(md::ApplicationIdentity {
        executable,
        name,
        version,
        engine,
        engine_version,
        app_id: guid_bytes(unsafe { *app_id }),
    })
}

pub unsafe fn database_application_from_windows(
    desc: *const ApplicationDesc,
    app_id: *const GUID,
) -> Result<md::StateObjectDatabaseApplication, String> {
    if desc.is_null() {
        return Err("Direct3D 12 state object database application descriptor is null".to_owned());
    }
    let desc = unsafe { &*desc };
    let (executable, name, version, engine, engine_version) =
        unsafe { application_fields_from_windows(desc) }?;
    Ok(md::StateObjectDatabaseApplication {
        executable,
        name,
        version,
        engine,
        engine_version,
        app_id: if app_id.is_null() {
            None
        } else {
            Some(guid_bytes(unsafe { *app_id }))
        },
    })
}

pub unsafe fn state_object_database_desc_from_windows(
    desc: *const StateObjectDatabaseDesc,
) -> Result<md::StateObjectDatabaseDesc, String> {
    if desc.is_null() {
        return Err("Direct3D 12 state object database descriptor is null".to_owned());
    }
    let desc = unsafe { &*desc };
    Ok(md::StateObjectDatabaseDesc {
        flags: desc.flags as u32,
        journal_mode: Some(desc.journal_mode as u32),
        busy_timeout_ms: Some(desc.busy_timeout_ms),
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

pub struct BuiltDatabaseApplication {
    desc: ApplicationDesc,
    app_id: Option<GUID>,
    _strings: Vec<Box<[u16]>>,
}

impl BuiltDatabaseApplication {
    pub fn build(model: &md::StateObjectDatabaseApplication) -> Self {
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
            app_id: model.app_id.map(guid_from_bytes),
            _strings: strings,
        }
    }

    pub fn desc(&self) -> *const ApplicationDesc {
        &self.desc
    }

    pub fn app_id(&self) -> Option<*const GUID> {
        self.app_id.as_ref().map(std::ptr::from_ref)
    }
}

fn wide_zero_terminated(value: &str) -> Vec<u16> {
    let mut units = value.encode_utf16().collect::<Vec<u16>>();
    units.push(0);
    units
}

fn database_result(result: HRESULT, what: &str) -> Result<(), String> {
    if result.0 < 0 {
        Err(format!("Direct3D 12 {what} failed: 0x{:08x}", result.0))
    } else {
        Ok(())
    }
}

pub struct StateObjectDatabaseFactory {
    raw: *mut c_void,
    extended: bool,
}

impl StateObjectDatabaseFactory {
    pub fn open() -> Result<Self, String> {
        let mut failure = HRESULT(0);
        for (iid, extended) in [
            (&IID_STATE_OBJECT_DATABASE_FACTORY1, true),
            (&IID_STATE_OBJECT_DATABASE_FACTORY, false),
        ] {
            let mut raw: *mut c_void = std::ptr::null_mut();
            let result = unsafe { get_interface(&CLSID_STATE_OBJECT_FACTORY, iid, &mut raw) };
            if result.0 >= 0 && !raw.is_null() {
                return Ok(Self { raw, extended });
            }
            if failure.0 == 0 {
                failure = result;
            }
        }
        Err(format!(
            "D3D12GetInterface for ID3D12StateObjectDatabaseFactory failed: 0x{:08x}",
            failure.0
        ))
    }

    pub fn create_database(&self, path: &str, flags: u32) -> Result<StateObjectDatabase, String> {
        let path = wide_zero_terminated(path);
        let function: unsafe extern "system" fn(
            *mut c_void,
            PCWSTR,
            i32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 3)) };
        let mut output: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            function(
                self.raw,
                PCWSTR(path.as_ptr()),
                flags as i32,
                &IID_STATE_OBJECT_DATABASE1,
                &mut output,
            )
        };
        database_result(result, "CreateStateObjectDatabase")?;
        if output.is_null() {
            return Err("Direct3D 12 CreateStateObjectDatabase returned no database".to_owned());
        }
        Ok(StateObjectDatabase {
            raw: output,
            extended: true,
        })
    }

    pub fn create_database1(
        &self,
        path: &str,
        desc: &StateObjectDatabaseDesc,
    ) -> Result<StateObjectDatabase, String> {
        if !self.extended {
            return Err(
                "Direct3D 12 state object database factory1 is unavailable for descriptor creation"
                    .to_owned(),
            );
        }
        let path = wide_zero_terminated(path);
        let function: unsafe extern "system" fn(
            *mut c_void,
            PCWSTR,
            *const StateObjectDatabaseDesc,
            *mut c_void,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 4)) };
        let mut output: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            function(
                self.raw,
                PCWSTR(path.as_ptr()),
                desc,
                std::ptr::null_mut(),
                &IID_STATE_OBJECT_DATABASE1,
                &mut output,
            )
        };
        database_result(result, "CreateStateObjectDatabase1")?;
        if output.is_null() {
            return Err("Direct3D 12 CreateStateObjectDatabase1 returned no database".to_owned());
        }
        Ok(StateObjectDatabase {
            raw: output,
            extended: true,
        })
    }
}

impl Drop for StateObjectDatabaseFactory {
    fn drop(&mut self) {
        unsafe { release(self.raw) };
    }
}

pub struct StateObjectDatabase {
    raw: *mut c_void,
    extended: bool,
}

impl StateObjectDatabase {
    pub fn set_application_desc(&self, desc: *const ApplicationDesc) -> Result<(), String> {
        let function: unsafe extern "system" fn(*mut c_void, *const ApplicationDesc) -> HRESULT =
            unsafe { std::mem::transmute(slot_function(self.raw, 3)) };
        database_result(
            unsafe { function(self.raw, desc) },
            "SetApplicationDescription",
        )
    }

    pub fn set_application_desc1(
        &self,
        desc: *const ApplicationDesc,
        app_id: *const GUID,
    ) -> Result<(), String> {
        if !self.extended {
            return Err("Direct3D 12 state object database1 is unavailable".to_owned());
        }
        let function: unsafe extern "system" fn(
            *mut c_void,
            *const ApplicationDesc,
            *const GUID,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 13)) };
        database_result(
            unsafe { function(self.raw, desc, app_id) },
            "SetApplicationDescription1",
        )
    }

    pub fn store_pipeline_state_desc(
        &self,
        key: *const c_void,
        key_size: u32,
        version: u32,
        desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
    ) -> Result<(), String> {
        let function: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            u32,
            u32,
            *const D3D12_PIPELINE_STATE_STREAM_DESC,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 5)) };
        database_result(
            unsafe { function(self.raw, key, key_size, version, desc) },
            "StorePipelineStateDescription",
        )
    }

    pub fn store_state_object_desc(
        &self,
        key: *const c_void,
        key_size: u32,
        version: u32,
        desc: *const D3D12_STATE_OBJECT_DESC,
        parent_key: *const c_void,
        parent_key_size: u32,
    ) -> Result<(), String> {
        let function: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            u32,
            u32,
            *const D3D12_STATE_OBJECT_DESC,
            *const c_void,
            u32,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 7)) };
        database_result(
            unsafe {
                function(
                    self.raw,
                    key,
                    key_size,
                    version,
                    desc,
                    parent_key,
                    parent_key_size,
                )
            },
            "StoreStateObjectDescription",
        )
    }

    pub fn begin_transaction(&self, kind: u32) -> Result<(), String> {
        if !self.extended {
            return Err("Direct3D 12 state object database1 is unavailable".to_owned());
        }
        let function: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT =
            unsafe { std::mem::transmute(slot_function(self.raw, 19)) };
        database_result(
            unsafe { function(self.raw, kind as i32) },
            "BeginTransaction",
        )
    }

    pub fn commit_transaction(&self) -> Result<(), String> {
        if !self.extended {
            return Err("Direct3D 12 state object database1 is unavailable".to_owned());
        }
        let function: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            unsafe { std::mem::transmute(slot_function(self.raw, 20)) };
        database_result(unsafe { function(self.raw) }, "CommitTransaction")
    }

    pub fn rollback_transaction(&self) -> Result<(), String> {
        if !self.extended {
            return Err("Direct3D 12 state object database1 is unavailable".to_owned());
        }
        let function: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            unsafe { std::mem::transmute(slot_function(self.raw, 21)) };
        database_result(unsafe { function(self.raw) }, "RollbackTransaction")
    }

    pub fn checkpoint(&self, mode: u32, journal_mode: u32) -> Result<i32, String> {
        if !self.extended {
            return Err("Direct3D 12 state object database1 is unavailable".to_owned());
        }
        let function: unsafe extern "system" fn(*mut c_void, i32, i32, *mut i32) -> HRESULT =
            unsafe { std::mem::transmute(slot_function(self.raw, 23)) };
        let mut previous = 0i32;
        let result = unsafe { function(self.raw, mode as i32, journal_mode as i32, &mut previous) };
        database_result(result, "Checkpoint")?;
        Ok(previous)
    }

    pub fn store_pipeline_state_desc1(
        &self,
        groups: *const DatabaseGroupKey,
        versions: *const u32,
        count: u32,
        desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
    ) -> Result<(), String> {
        if !self.extended {
            return Err("Direct3D 12 state object database1 is unavailable".to_owned());
        }
        let function: unsafe extern "system" fn(
            *mut c_void,
            *const DatabaseGroupKey,
            *const u32,
            u32,
            *const D3D12_PIPELINE_STATE_STREAM_DESC,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 24)) };
        database_result(
            unsafe { function(self.raw, groups, versions, count, desc) },
            "StorePipelineStateDescription1",
        )
    }

    pub fn store_state_object_desc1(
        &self,
        groups: *const DatabaseGroupKey,
        versions: *const u32,
        count: u32,
        desc: *const D3D12_STATE_OBJECT_DESC,
        parent_group_key: *const DatabaseGroupKey,
        created_object: *mut c_void,
        grow_from_object: *mut c_void,
    ) -> Result<(), String> {
        if !self.extended {
            return Err("Direct3D 12 state object database1 is unavailable".to_owned());
        }
        let function: unsafe extern "system" fn(
            *mut c_void,
            *const DatabaseGroupKey,
            *const u32,
            u32,
            *const D3D12_STATE_OBJECT_DESC,
            *const DatabaseGroupKey,
            *mut c_void,
            *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(slot_function(self.raw, 25)) };
        database_result(
            unsafe {
                function(
                    self.raw,
                    groups,
                    versions,
                    count,
                    desc,
                    parent_group_key,
                    created_object,
                    grow_from_object,
                )
            },
            "StoreStateObjectDescription1",
        )
    }
}

impl Drop for StateObjectDatabase {
    fn drop(&mut self) {
        unsafe { release(self.raw) };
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

pub const RAYTRACING_ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_ARRAY: i32 = 2;
pub const RAYTRACING_GEOMETRY_TYPE_OMM_TRIANGLES: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RaytracingOpacityMicromapHistogramEntry {
    pub count: u32,
    pub subdivision_level: u32,
    pub format: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaytracingOpacityMicromapArrayDesc {
    pub num_omm_histogram_entries: u32,
    pub p_omm_histogram: *const RaytracingOpacityMicromapHistogramEntry,
    pub input_buffer: u64,
    pub per_omm_descs: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaytracingGeometryOmmLinkageDesc {
    pub opacity_micromap_index_buffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
    pub opacity_micromap_index_format: DXGI_FORMAT,
    pub opacity_micromap_base_location: u32,
    pub opacity_micromap_array: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaytracingGeometryOmmTrianglesDesc {
    pub p_triangles: *const D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    pub p_omm_linkage: *const RaytracingGeometryOmmLinkageDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union RaytracingGeometryDesc0 {
    pub triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    pub aabbs: D3D12_RAYTRACING_GEOMETRY_AABBS_DESC,
    pub omm_triangles: RaytracingGeometryOmmTrianglesDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RaytracingGeometryDesc {
    pub ty: D3D12_RAYTRACING_GEOMETRY_TYPE,
    pub flags: D3D12_RAYTRACING_GEOMETRY_FLAGS,
    pub anonymous: RaytracingGeometryDesc0,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union RaytracingBuildInputs0 {
    pub instance_descs: u64,
    pub p_geometry_descs: *const RaytracingGeometryDesc,
    pub pp_geometry_descs: *const *const RaytracingGeometryDesc,
    pub p_opacity_micromap_array_desc: *const RaytracingOpacityMicromapArrayDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RaytracingBuildInputs {
    pub ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE,
    pub flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS,
    pub num_descs: u32,
    pub descs_layout: D3D12_ELEMENTS_LAYOUT,
    pub anonymous: RaytracingBuildInputs0,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RaytracingBuildDesc {
    pub dest_acceleration_structure_data: u64,
    pub inputs: RaytracingBuildInputs,
    pub source_acceleration_structure_data: u64,
    pub scratch_acceleration_structure_data: u64,
}

const _: () = {
    assert!(size_of::<ShaderCacheSessionDesc1>() == 64);
    assert!(size_of::<ShaderCacheSessionSubobjectDesc>() == 16);
    assert!(size_of::<TextureCopyRegion>() == 24);
    assert!(size_of::<TextureCopyDesc>() == 72);
    assert!(size_of::<ClearTextureDesc>() == 40);
    assert!(size_of::<FillBufferDesc>() == 48);
    assert!(size_of::<LinearAlgebraMatrixConversionDestInfo>() == 24);
    assert!(size_of::<LinearAlgebraMatrixConversionSrcInfo>() == 16);
    assert!(size_of::<LinearAlgebraMatrixConversionData>() == 16);
    assert!(size_of::<LinearAlgebraMatrixConversionInfo>() == 56);
    assert!(align_of::<LinearAlgebraMatrixConversionInfo>() == 8);
    assert!(size_of::<StateObjectDatabaseDesc>() == 12);
    assert!(size_of::<DatabaseGroupKey>() == 16);
    assert!(size_of::<ExistingCollectionByKeyDesc>() == 24);
    assert!(size_of::<RaytracingOpacityMicromapHistogramEntry>() == 12);
    assert!(size_of::<RaytracingOpacityMicromapArrayDesc>() == 40);
    assert!(size_of::<RaytracingGeometryOmmLinkageDesc>() == 32);
    assert!(size_of::<RaytracingGeometryOmmTrianglesDesc>() == 16);
    assert!(size_of::<RaytracingGeometryDesc>() == size_of::<D3D12_RAYTRACING_GEOMETRY_DESC>());
    assert!(
        size_of::<RaytracingBuildInputs>()
            == size_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>()
    );
    assert!(
        size_of::<RaytracingBuildDesc>()
            == size_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>()
    );
    assert!(align_of::<RaytracingGeometryDesc>() == align_of::<D3D12_RAYTRACING_GEOMETRY_DESC>());
    assert!(
        align_of::<RaytracingBuildInputs>()
            == align_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>()
    );
    assert!(
        align_of::<RaytracingBuildDesc>()
            == align_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>()
    );
    assert!(
        std::mem::offset_of!(RaytracingGeometryDesc, ty)
            == std::mem::offset_of!(D3D12_RAYTRACING_GEOMETRY_DESC, Type)
    );
    assert!(
        std::mem::offset_of!(RaytracingGeometryDesc, flags)
            == std::mem::offset_of!(D3D12_RAYTRACING_GEOMETRY_DESC, Flags)
    );
    assert!(
        std::mem::offset_of!(RaytracingGeometryDesc, anonymous)
            == std::mem::offset_of!(D3D12_RAYTRACING_GEOMETRY_DESC, Anonymous)
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, ty)
            == std::mem::offset_of!(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, Type)
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, flags)
            == std::mem::offset_of!(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, Flags)
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, num_descs)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
                NumDescs
            )
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, descs_layout)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
                DescsLayout
            )
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, anonymous)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
                Anonymous
            )
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildDesc, dest_acceleration_structure_data)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
                DestAccelerationStructureData
            )
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildDesc, inputs)
            == std::mem::offset_of!(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC, Inputs)
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildDesc, source_acceleration_structure_data)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
                SourceAccelerationStructureData
            )
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildDesc, scratch_acceleration_structure_data)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
                ScratchAccelerationStructureData
            )
    );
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

pub unsafe fn create_committed_resource4(
    device: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const ResourceDesc2,
    initial_layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *mut c_void,
    castable_count: u32,
    castable_formats: *const DXGI_FORMAT,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_HEAP_PROPERTIES,
        D3D12_HEAP_FLAGS,
        *const ResourceDesc2,
        D3D12_BARRIER_LAYOUT,
        *const D3D12_CLEAR_VALUE,
        *mut c_void,
        u32,
        *const DXGI_FORMAT,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE16_BASE + DEVICE16_CREATE_COMMITTED_RESOURCE4,
        ))
    };
    unsafe {
        function(
            device,
            heap_properties,
            heap_flags,
            desc,
            initial_layout,
            clear,
            protected_session,
            castable_count,
            castable_formats,
            riid,
            output,
        )
    }
}

pub unsafe fn create_placed_resource3(
    device: *mut c_void,
    heap: *mut c_void,
    heap_offset: u64,
    desc: *const ResourceDesc2,
    initial_layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    castable_count: u32,
    castable_formats: *const DXGI_FORMAT,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u64,
        *const ResourceDesc2,
        D3D12_BARRIER_LAYOUT,
        *const D3D12_CLEAR_VALUE,
        u32,
        *const DXGI_FORMAT,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE16_BASE + DEVICE16_CREATE_PLACED_RESOURCE3,
        ))
    };
    unsafe {
        function(
            device,
            heap,
            heap_offset,
            desc,
            initial_layout,
            clear,
            castable_count,
            castable_formats,
            riid,
            output,
        )
    }
}

pub unsafe fn get_copyable_footprints2(
    device: *mut c_void,
    desc: *const ResourceDesc2,
    first_subresource: u32,
    num_subresources: u32,
    base_offset: u64,
    layouts: *mut D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    num_rows: *mut u32,
    row_sizes: *mut u64,
    total_bytes: *mut u64,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const ResourceDesc2,
        u32,
        u32,
        u64,
        *mut D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        *mut u32,
        *mut u64,
        *mut u64,
    ) = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE16_BASE + DEVICE16_GET_COPYABLE_FOOTPRINTS2,
        ))
    };
    unsafe {
        function(
            device,
            desc,
            first_subresource,
            num_subresources,
            base_offset,
            layouts,
            num_rows,
            row_sizes,
            total_bytes,
        );
    }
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
    groups: *const BarrierGroup,
    group_count: u32,
    fences: *const *mut c_void,
    fence_count: u32,
    values: *const u64,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const BarrierGroup,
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
    groups: *const BarrierGroup,
    group_count: u32,
    fence: *mut c_void,
    value: u64,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const BarrierGroup,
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

pub unsafe fn barrier(list: *mut c_void, groups: *const BarrierGroup, group_count: u32) {
    const SLOT: usize = std::mem::offset_of!(
        windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList7_Vtbl,
        Barrier
    ) / 8;
    let function: unsafe extern "system" fn(*mut c_void, u32, *const BarrierGroup) =
        unsafe { std::mem::transmute(slot_function(list, SLOT)) };
    unsafe { function(list, group_count, groups) };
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

pub unsafe fn device15_try_create_shader_resource_view(
    device: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D12_SHADER_RESOURCE_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_SHADER_RESOURCE_VIEW_DESC,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_TRY_CREATE_SHADER_RESOURCE_VIEW,
        ))
    };
    unsafe { function(device, resource, desc, dest) }
}

pub unsafe fn device15_try_create_unordered_access_view(
    device: *mut c_void,
    resource: *mut c_void,
    counter: *mut c_void,
    desc: *const D3D12_UNORDERED_ACCESS_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const D3D12_UNORDERED_ACCESS_VIEW_DESC,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_TRY_CREATE_UNORDERED_ACCESS_VIEW,
        ))
    };
    unsafe { function(device, resource, counter, desc, dest) }
}

pub unsafe fn device15_try_create_constant_buffer_view(
    device: *mut c_void,
    desc: *const D3D12_CONSTANT_BUFFER_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_CONSTANT_BUFFER_VIEW_DESC,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_TRY_CREATE_CONSTANT_BUFFER_VIEW,
        ))
    };
    unsafe { function(device, desc, dest) }
}

pub unsafe fn device15_try_create_sampler2(
    device: *mut c_void,
    desc: *const D3D12_SAMPLER_DESC2,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_SAMPLER_DESC2,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_TRY_CREATE_SAMPLER2,
        ))
    };
    unsafe { function(device, desc, dest) }
}

pub unsafe fn device15_try_create_render_target_view(
    device: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D12_RENDER_TARGET_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_RENDER_TARGET_VIEW_DESC,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_TRY_CREATE_RENDER_TARGET_VIEW,
        ))
    };
    unsafe { function(device, resource, desc, dest) }
}

pub unsafe fn device15_try_create_depth_stencil_view(
    device: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D12_DEPTH_STENCIL_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_DEPTH_STENCIL_VIEW_DESC,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_TRY_CREATE_DEPTH_STENCIL_VIEW,
        ))
    };
    unsafe { function(device, resource, desc, dest) }
}

pub unsafe fn device15_try_create_sampler_feedback_unordered_access_view(
    device: *mut c_void,
    targeted: *mut c_void,
    feedback: *mut c_void,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_TRY_CREATE_SAMPLER_FEEDBACK_UNORDERED_ACCESS_VIEW,
        ))
    };
    unsafe { function(device, targeted, feedback, dest) }
}

pub unsafe fn device15_create_query_heap1(
    device: *mut c_void,
    desc: *const D3D12_QUERY_HEAP_DESC,
    flags: i32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_QUERY_HEAP_DESC,
        i32,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_CREATE_QUERY_HEAP1,
        ))
    };
    unsafe { function(device, desc, flags, riid, output) }
}

pub unsafe fn device15_resolve_query_data(
    device: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    start_index: u32,
    query_count: u32,
    data: *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        D3D12_QUERY_TYPE,
        u32,
        u32,
        *mut c_void,
    ) -> HRESULT = unsafe {
        std::mem::transmute(slot_function(
            device,
            DEVICE15_BASE + DEVICE15_RESOLVE_QUERY_DATA,
        ))
    };
    unsafe { function(device, heap, query_type, start_index, query_count, data) }
}

pub unsafe fn command_list13_convert_linear_algebra_matrix(
    list: *mut c_void,
    desc: *const LinearAlgebraMatrixConversionInfo,
    count: u32,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const LinearAlgebraMatrixConversionInfo,
        u32,
    ) = unsafe {
        std::mem::transmute(slot_function(
            list,
            COMMAND_LIST13_BASE + COMMAND_LIST13_CONVERT_LINEAR_ALGEBRA_MATRIX,
        ))
    };
    unsafe { function(list, desc, count) };
}

pub unsafe fn device_tools2_set_user_defined_annotation_mode(
    object: *mut c_void,
    mode: i32,
) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT =
        unsafe { std::mem::transmute(slot_function(object, 6)) };
    unsafe { function(object, mode) }
}

pub unsafe fn device_dump_file_configure(object: *mut c_void, options: u32) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT =
        unsafe { std::mem::transmute(slot_function(object, 3)) };
    unsafe { function(object, options) }
}

pub unsafe fn device_dump_file_retain(object: *mut c_void, retain: i32) {
    let function: unsafe extern "system" fn(*mut c_void, i32) =
        unsafe { std::mem::transmute(slot_function(object, 6)) };
    unsafe { function(object, retain) };
}

pub unsafe fn debug7_set_enable_driver_reported_messages(object: *mut c_void, enable: i32) {
    let function: unsafe extern "system" fn(*mut c_void, i32) =
        unsafe { std::mem::transmute(slot_function(object, 10)) };
    unsafe { function(object, enable) };
}

pub unsafe fn pipeline_state1_get_root_signature(
    object: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(slot_function(object, PIPELINE_STATE_SLOTS)) };
    unsafe { function(object, riid, output) }
}

pub unsafe fn state_object_properties2_get_global_root_signature_for_program(
    object: *mut c_void,
    name: *const u16,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const u16,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(slot_function(object, 8)) };
    unsafe { function(object, name, riid, output) }
}

pub unsafe fn state_object_properties2_get_global_root_signature_for_shader(
    object: *mut c_void,
    name: *const u16,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const u16,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(slot_function(object, 9)) };
    unsafe { function(object, name, riid, output) }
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

pub const IID_DEVICE_RAYTRACING2: GUID = GUID::from_u128(0x26f298b3_2e8b_4326_888d_6e06ec5c1982);
pub const IID_COMMAND_LIST_RAYTRACING2: GUID =
    GUID::from_u128(0x7a2f39e7_4db3_4488_b04f_0fb3117a0062);
pub const IID_COMMAND_LIST_GPU_COPY_DESCRIPTORS: GUID =
    GUID::from_u128(0xfee4d6cf_3f7f_4090_8a71_abd58236df08);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtAsOperationPrebuildInfo {
    pub result_data_max_size_in_bytes: u64,
    pub scratch_data_size_in_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtAsClusterLimits {
    pub max_arg_count: u32,
    pub max_geometry_index_value: u32,
    pub max_unique_geometry_index_and_flags_count_per_cluster: u32,
    pub max_triangle_count_per_cluster: u32,
    pub max_unique_vertex_index_count_per_cluster: u32,
    pub max_total_triangle_count: u32,
    pub max_sum_of_unique_vertex_index_counts: u32,
    pub max_opacity_micromap_indices_per_cluster: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsClusterTrianglesInputsDesc {
    pub cluster_limits: RtAsClusterLimits,
    pub flags: i32,
    pub mode: i32,
    pub vertex_format: i32,
    pub index_format: i32,
    pub geometry_index_and_flags_index_format: i32,
    pub opacity_micromap_index_format: i32,
    pub position_parameter: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsClusterTemplateTrianglesInputsDesc {
    pub cluster_limits: RtAsClusterLimits,
    pub flags: i32,
    pub mode: i32,
    pub vertex_hint_format: i32,
    pub vertex_instantiation_format: i32,
    pub index_format: i32,
    pub geometry_index_and_flags_index_format: i32,
    pub opacity_micromap_index_format: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsInstantiateClusterTemplateInputsDesc {
    pub cluster_limits: RtAsClusterLimits,
    pub flags: i32,
    pub mode: i32,
    pub vertex_source_format: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsClasInputsDesc {
    pub flags: i32,
    pub max_arg_count: u32,
    pub mode: i32,
    pub max_total_clas_count: u32,
    pub max_clas_count_per_arg: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsClusterMovesDesc {
    pub flags: i32,
    pub max_arg_count: u32,
    pub mode: i32,
    pub move_type: i32,
    pub max_bytes_moved: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsPartitionedTlasInputsDesc {
    pub flags: i32,
    pub instance_count: u32,
    pub max_instance_per_partition_count: u32,
    pub partition_count: u32,
    pub max_instance_in_global_partition_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuVirtualAddressAndStride {
    pub start_address: u64,
    pub stride_in_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsBatchedOperationData {
    pub address_resolution_flags: i32,
    pub batch_result_data: u64,
    pub batch_scratch_data: u64,
    pub result_address_array: GpuVirtualAddressAndStride,
    pub result_size_array: GpuVirtualAddressAndStride,
    pub indirect_argument_array: GpuVirtualAddressAndStride,
    pub indirect_argument_array_size: u64,
    pub tools_info: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RtAsPartitionedTlasOperationData {
    pub source_acceleration_structure_data: u64,
    pub dest_acceleration_structure_data: u64,
    pub scratch_acceleration_structure_data: u64,
    pub indirect_partitioned_tlas_op_count: u64,
    pub indirect_partitioned_tlas_ops: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union RtAsOperationInputsData {
    pub clas_desc: *const RtAsClasInputsDesc,
    pub cluster_triangles_desc: *const RtAsClusterTrianglesInputsDesc,
    pub cluster_template_triangles_desc: *const RtAsClusterTemplateTrianglesInputsDesc,
    pub instantiate_cluster_template_desc: *const RtAsInstantiateClusterTemplateInputsDesc,
    pub cluster_moves_desc: *const RtAsClusterMovesDesc,
    pub partitioned_tlas_inputs_desc: *const RtAsPartitionedTlasInputsDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RtAsOperationInputs {
    pub kind: i32,
    pub data: RtAsOperationInputsData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union RtAsOperationDataUnion {
    pub batched_operation_data: *const RtAsBatchedOperationData,
    pub partitioned_tlas_operation_data: *const RtAsPartitionedTlasOperationData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RtAsOperationDesc {
    pub inputs: RtAsOperationInputs,
    pub data: RtAsOperationDataUnion,
}

pub unsafe fn rtas_operation_prebuild_info(
    native: *mut c_void,
    desc: *const RtAsOperationInputs,
    info: *mut RtAsOperationPrebuildInfo,
) {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const RtAsOperationInputs,
        *mut RtAsOperationPrebuildInfo,
    ) = unsafe { std::mem::transmute(slot_function(native, 3)) };
    unsafe { function(native, desc, info) };
}

pub unsafe fn execute_indirect_rtas_operations(
    native: *mut c_void,
    count: u32,
    descs: *const RtAsOperationDesc,
    flags: u32,
) {
    let function: unsafe extern "system" fn(*mut c_void, u32, *const RtAsOperationDesc, u32) =
        unsafe { std::mem::transmute(slot_function(native, 3)) };
    unsafe { function(native, count, descs, flags) };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopyDescriptorsRange {
    pub num_descriptors: u32,
    pub dest_range_start: u64,
    pub src_range_start: u64,
}

pub unsafe fn command_list_copy_descriptors(
    native: *mut c_void,
    count: u32,
    ranges: *const CopyDescriptorsRange,
    heap_type: i32,
) {
    let function: unsafe extern "system" fn(*mut c_void, u32, *const CopyDescriptorsRange, i32) =
        unsafe { std::mem::transmute(slot_function(native, 3)) };
    unsafe { function(native, count, ranges, heap_type) };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuDescriptorHandle {
    pub ptr: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DescriptorHeapBarrier {
    pub sync_before: i32,
    pub sync_after: i32,
    pub access_before: i32,
    pub access_after: i32,
    pub base_descriptor: GpuDescriptorHandle,
    pub num_descriptors: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BarrierGroup {
    pub kind: i32,
    pub num_barriers: u32,
    pub barriers: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SerializedRootSignature {
    pub blob: *const c_void,
    pub size_in_bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PartialGraphicsProgramDesc {
    pub program_name: *const u16,
    pub num_exports: u32,
    pub exports: *const *const u16,
    pub num_subobjects: u32,
    pub subobjects: *const *const c_void,
    pub program_type: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct OutputLinkageElementDesc {
    pub semantic_name: *const u8,
    pub semantic_index: u32,
    pub start_component: u8,
    pub component_count: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct OutputLinkageSignatureDesc {
    pub elements: *const OutputLinkageElementDesc,
    pub num_elements: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PrerasterizationShadersPartialProgramFieldsDesc {
    pub exclude_ps: i32,
    pub late_link_input_layout_subobject: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PixelShaderPartialProgramFieldsDesc {
    pub line_rasterization_mode: i32,
    pub forced_sample_count: u32,
    pub alpha_to_coverage_enable: i32,
    pub dual_source_blend_enable: i32,
    pub late_link_rasterizer_subobject: i32,
    pub late_link_blend_subobject: i32,
    pub late_link_sample_mask_subobject: i32,
    pub late_link_sample_desc_subobject: i32,
    pub late_link_depth_stencil_format_subobject: i32,
    pub late_link_render_target_format_subobject: i32,
    pub late_link_depth_stencil_subobject: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MlirProgramDesc {
    pub program_name: *const u16,
    pub bytecode: *const c_void,
    pub bytecode_size_in_bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MlirProgramCpuBinding {
    pub data: *const c_void,
    pub data_size_in_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union MlirProgramBindingData {
    pub gpu_virtual_address_binding:
        windows::Win32::Graphics::Direct3D12::D3D12_GPU_VIRTUAL_ADDRESS_RANGE,
    pub gpu_descriptor_binding: GpuDescriptorHandle,
    pub cpu_binding: MlirProgramCpuBinding,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MlirProgramBinding {
    pub bind_point_index: u32,
    pub flags: i32,
    pub kind: i32,
    pub data: MlirProgramBindingData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MlirProgramBindings {
    pub num_bindings: u32,
    pub bindings: *const MlirProgramBinding,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SetMlirProgramDesc {
    pub program_identifier: windows::Win32::Graphics::Direct3D12::D3D12_PROGRAM_IDENTIFIER,
    pub flags: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union SetProgramDescData {
    pub generic_pipeline: windows::Win32::Graphics::Direct3D12::D3D12_SET_GENERIC_PIPELINE_DESC,
    pub raytracing_pipeline:
        windows::Win32::Graphics::Direct3D12::D3D12_SET_RAYTRACING_PIPELINE_DESC,
    pub work_graph: windows::Win32::Graphics::Direct3D12::D3D12_SET_WORK_GRAPH_DESC,
    pub mlir_program: SetMlirProgramDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SetProgramDesc {
    pub kind: i32,
    pub data: SetProgramDescData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union DispatchGraphDescData {
    pub node_cpu_input: windows::Win32::Graphics::Direct3D12::D3D12_NODE_CPU_INPUT,
    pub node_gpu_input: u64,
    pub multi_node_cpu_input: windows::Win32::Graphics::Direct3D12::D3D12_MULTI_NODE_CPU_INPUT,
    pub multi_node_gpu_input: u64,
    pub mlir_program_bindings: MlirProgramBindings,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DispatchGraphDesc {
    pub mode: i32,
    pub data: DispatchGraphDescData,
}

pub unsafe fn set_program_raw(list: *mut c_void, desc: *const SetProgramDesc) {
    const SLOT: usize = std::mem::offset_of!(
        windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList10_Vtbl,
        SetProgram
    ) / 8;
    let function: unsafe extern "system" fn(*mut c_void, *const SetProgramDesc) =
        unsafe { std::mem::transmute(slot_function(list, SLOT)) };
    unsafe { function(list, desc) };
}

pub unsafe fn dispatch_graph_raw(list: *mut c_void, desc: *const DispatchGraphDesc) {
    const SLOT: usize = std::mem::offset_of!(
        windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList10_Vtbl,
        DispatchGraph
    ) / 8;
    let function: unsafe extern "system" fn(*mut c_void, *const DispatchGraphDesc) =
        unsafe { std::mem::transmute(slot_function(list, SLOT)) };
    unsafe { function(list, desc) };
}

const _: () = {
    assert!(size_of::<RtAsOperationPrebuildInfo>() == 16);
    assert!(size_of::<RtAsClusterLimits>() == 32);
    assert!(size_of::<RtAsClusterTrianglesInputsDesc>() == 60);
    assert!(size_of::<RtAsClusterTemplateTrianglesInputsDesc>() == 60);
    assert!(size_of::<RtAsInstantiateClusterTemplateInputsDesc>() == 44);
    assert!(size_of::<RtAsClasInputsDesc>() == 20);
    assert!(size_of::<RtAsClusterMovesDesc>() == 24);
    assert!(size_of::<RtAsPartitionedTlasInputsDesc>() == 20);
    assert!(size_of::<RtAsBatchedOperationData>() == 88);
    assert!(size_of::<RtAsPartitionedTlasOperationData>() == 40);
    assert!(size_of::<RtAsOperationInputs>() == 16);
    assert!(size_of::<RtAsOperationDesc>() == 24);
    assert!(size_of::<CopyDescriptorsRange>() == 24);
    assert!(size_of::<DescriptorHeapBarrier>() == 32);
    assert!(size_of::<BarrierGroup>() == 16);
    assert!(size_of::<PartialGraphicsProgramDesc>() == 48);
    assert!(size_of::<OutputLinkageElementDesc>() == 16);
    assert!(size_of::<OutputLinkageSignatureDesc>() == 16);
    assert!(size_of::<PrerasterizationShadersPartialProgramFieldsDesc>() == 8);
    assert!(size_of::<PixelShaderPartialProgramFieldsDesc>() == 44);
    assert!(size_of::<MlirProgramDesc>() == 24);
    assert!(size_of::<MlirProgramBinding>() == 32);
    assert!(size_of::<MlirProgramBindings>() == 16);
    assert!(size_of::<SetMlirProgramDesc>() == 40);
    assert!(size_of::<SetProgramDesc>() == 88);
    assert!(size_of::<DispatchGraphDesc>() == 32);
    assert!(
        size_of::<SetProgramDesc>()
            == size_of::<windows::Win32::Graphics::Direct3D12::D3D12_SET_PROGRAM_DESC>()
    );
    assert!(
        size_of::<DispatchGraphDesc>()
            == size_of::<windows::Win32::Graphics::Direct3D12::D3D12_DISPATCH_GRAPH_DESC>()
    );
};
