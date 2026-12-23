use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::Ordering;

use godray_core::ObjectId;
use godray_model::direct3d as md;
use windows::Win32::Foundation::{HMODULE, HWND, LUID};
use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12DeviceChild, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE, DXGI_FORMAT};
use windows::Win32::Graphics::Dxgi::{
    DXGI_GPU_PREFERENCE, DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_SWAP_CHAIN_DESC,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_CHAIN_FULLSCREEN_DESC, IDXGIAdapter,
    IDXGIAdapter_Vtbl, IDXGIAdapter1, IDXGIAdapter2, IDXGIAdapter3, IDXGIAdapter4,
    IDXGIAdapter4_Vtbl, IDXGIDevice, IDXGIDevice_Vtbl, IDXGIDevice1, IDXGIDevice2, IDXGIDevice3,
    IDXGIDevice4, IDXGIDevice4_Vtbl, IDXGIDeviceSubObject, IDXGIFactory, IDXGIFactory_Vtbl,
    IDXGIFactory1, IDXGIFactory1_Vtbl, IDXGIFactory2, IDXGIFactory2_Vtbl, IDXGIFactory3,
    IDXGIFactory4, IDXGIFactory4_Vtbl, IDXGIFactory5, IDXGIFactory6, IDXGIFactory6_Vtbl,
    IDXGIFactory7, IDXGIFactory7_Vtbl, IDXGIObject, IDXGIObject_Vtbl, IDXGISwapChain,
    IDXGISwapChain_Vtbl, IDXGISwapChain1, IDXGISwapChain1_Vtbl, IDXGISwapChain2, IDXGISwapChain3,
    IDXGISwapChain3_Vtbl, IDXGISwapChain4, IDXGISwapChain4_Vtbl,
};
use windows::core::{GUID, HRESULT, Interface};

use super::{
    Kind, State, Wrapper, abort_capture, begin_frame, finish_frame, forwarder, publish_capture,
    raw_release, register_resource, set_common, state, unwrap_object_pointer, wait_all_queues_idle,
    wrap_object, wrap_resource_handle, wrapper_from,
};
use crate::windows::translate::resource;

#[derive(Default)]
pub(super) struct DxgiState {
    pub(super) swapchains: BTreeMap<u32, LiveSwapchain>,
}

pub(super) struct LiveSwapchain {
    pub(super) desc: md::SwapchainDesc,
    pub(super) buffer_count: u32,
    pub(super) next_index: u32,
    pub(super) buffers: BTreeMap<u32, u32>,
    pub(super) device_inner: usize,
}

pub(super) fn factory_candidates() -> Vec<GUID> {
    vec![
        IDXGIObject::IID,
        IDXGIFactory::IID,
        IDXGIFactory1::IID,
        IDXGIFactory2::IID,
        IDXGIFactory3::IID,
        IDXGIFactory4::IID,
        IDXGIFactory5::IID,
        IDXGIFactory6::IID,
        IDXGIFactory7::IID,
    ]
}

pub(super) fn swapchain_candidates() -> Vec<GUID> {
    vec![
        IDXGIObject::IID,
        IDXGIDeviceSubObject::IID,
        IDXGISwapChain::IID,
        IDXGISwapChain1::IID,
        IDXGISwapChain2::IID,
        IDXGISwapChain3::IID,
        IDXGISwapChain4::IID,
    ]
}

pub(super) fn device_candidates() -> Vec<GUID> {
    vec![
        IDXGIObject::IID,
        IDXGIDevice::IID,
        IDXGIDevice1::IID,
        IDXGIDevice2::IID,
        IDXGIDevice3::IID,
        IDXGIDevice4::IID,
    ]
}

pub(super) fn is_device_iid(iid: &GUID) -> bool {
    [
        IDXGIDevice::IID,
        IDXGIDevice1::IID,
        IDXGIDevice2::IID,
        IDXGIDevice3::IID,
        IDXGIDevice4::IID,
    ]
    .contains(iid)
}

pub(super) fn adapter_candidates() -> Vec<GUID> {
    vec![
        IDXGIObject::IID,
        IDXGIAdapter::IID,
        IDXGIAdapter1::IID,
        IDXGIAdapter2::IID,
        IDXGIAdapter3::IID,
        IDXGIAdapter4::IID,
    ]
}

fn swapchain_table_length() -> usize {
    std::mem::size_of::<IDXGISwapChain4_Vtbl>() / 8
}

fn factory_table_length() -> usize {
    std::mem::size_of::<IDXGIFactory7_Vtbl>() / 8
}

unsafe fn original_factory_0() -> unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT
{
    let address = super::ORIGINAL_CREATE_FACTORY_0.load(Ordering::Acquire);
    if address == 0 {
        abort_capture("CreateDXGIFactory was called without a captured entry point");
    }
    unsafe { std::mem::transmute(address) }
}

unsafe fn original_factory_1() -> unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT
{
    let address = super::ORIGINAL_CREATE_FACTORY_1.load(Ordering::Acquire);
    if address == 0 {
        abort_capture("CreateDXGIFactory1 was called without a captured entry point");
    }
    unsafe { std::mem::transmute(address) }
}

unsafe fn original_factory_2()
-> unsafe extern "system" fn(u32, *const GUID, *mut *mut c_void) -> HRESULT {
    let address = super::ORIGINAL_CREATE_FACTORY_2.load(Ordering::Acquire);
    if address == 0 {
        abort_capture("CreateDXGIFactory2 was called without a captured entry point");
    }
    unsafe { std::mem::transmute(address) }
}

unsafe fn wrap_factory(raw: *mut c_void) -> *mut c_void {
    let slots = factory_table_length();
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(IDXGIFactory_Vtbl, EnumAdapters) / 8] =
        factory_enum_adapters as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory1_Vtbl, EnumAdapters1) / 8] =
        factory_enum_adapters1 as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory_Vtbl, CreateSwapChain) / 8] =
        factory_create_swap_chain as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory_Vtbl, CreateSoftwareAdapter) / 8] =
        factory_create_software_adapter as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory2_Vtbl, CreateSwapChainForHwnd) / 8] =
        factory_create_swap_chain_for_hwnd as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory2_Vtbl, CreateSwapChainForComposition) / 8] =
        factory_create_swap_chain_for_composition as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory4_Vtbl, EnumAdapterByLuid) / 8] =
        factory_enum_adapter_by_luid as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory4_Vtbl, EnumWarpAdapter) / 8] =
        factory_enum_warp_adapter as *const () as usize;
    table[std::mem::offset_of!(IDXGIFactory6_Vtbl, EnumAdapterByGpuPreference) / 8] =
        factory_enum_adapter_by_gpu_preference as *const () as usize;
    set_common(&mut table);
    unsafe { wrap_object(raw, Kind::Factory, 0, table) }
}

fn dxgi_device_table() -> Vec<usize> {
    let slots = std::mem::size_of::<IDXGIDevice4_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(IDXGIObject_Vtbl, GetParent) / 8] =
        device_get_parent as *const () as usize;
    table[std::mem::offset_of!(IDXGIDevice_Vtbl, GetAdapter) / 8] =
        device_get_adapter as *const () as usize;
    set_common(&mut table);
    table
}

fn dxgi_adapter_table() -> Vec<usize> {
    let slots = std::mem::size_of::<IDXGIAdapter4_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(IDXGIObject_Vtbl, GetParent) / 8] =
        adapter_get_parent as *const () as usize;
    set_common(&mut table);
    table
}

pub(super) unsafe fn wrap_dxgi_device(raw: *mut c_void) -> *mut c_void {
    let table = dxgi_device_table();
    unsafe { wrap_object(raw, Kind::DxgiDevice, 0, table) }
}

pub(super) unsafe fn wrap_dxgi_adapter(raw: *mut c_void) -> *mut c_void {
    let table = dxgi_adapter_table();
    unsafe { wrap_object(raw, Kind::DxgiAdapter, 0, table) }
}

unsafe fn wrap_adapter_output(result: HRESULT, output: *mut *mut c_void) -> HRESULT {
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { wrap_dxgi_adapter(raw) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_get_parent(
    this: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIDevice_Vtbl) };
    let result = unsafe { (vtable.base__.GetParent)(wrapper.inner, riid, output) };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe extern "system" fn device_get_adapter(
    this: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIDevice_Vtbl) };
    let result = unsafe { (vtable.GetAdapter)(wrapper.inner, output) };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe extern "system" fn adapter_get_parent(
    this: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIAdapter_Vtbl) };
    let result = unsafe { (vtable.base__.GetParent)(wrapper.inner, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { wrap_factory(raw) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn factory_enum_adapters(
    this: *mut c_void,
    index: u32,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory_Vtbl) };
    let result = unsafe { (vtable.EnumAdapters)(wrapper.inner, index, output) };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe extern "system" fn factory_enum_adapters1(
    this: *mut c_void,
    index: u32,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory1_Vtbl) };
    let result = unsafe { (vtable.EnumAdapters1)(wrapper.inner, index, output) };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe extern "system" fn factory_create_software_adapter(
    this: *mut c_void,
    module: HMODULE,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory_Vtbl) };
    let result = unsafe { (vtable.CreateSoftwareAdapter)(wrapper.inner, module, output) };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe extern "system" fn factory_enum_adapter_by_luid(
    this: *mut c_void,
    luid: LUID,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory4_Vtbl) };
    let result = unsafe { (vtable.EnumAdapterByLuid)(wrapper.inner, luid, riid, output) };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe extern "system" fn factory_enum_warp_adapter(
    this: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory4_Vtbl) };
    let result = unsafe { (vtable.EnumWarpAdapter)(wrapper.inner, riid, output) };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe extern "system" fn factory_enum_adapter_by_gpu_preference(
    this: *mut c_void,
    index: u32,
    preference: DXGI_GPU_PREFERENCE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory6_Vtbl) };
    let result = unsafe {
        (vtable.EnumAdapterByGpuPreference)(wrapper.inner, index, preference, riid, output)
    };
    unsafe { wrap_adapter_output(result, output) }
}

unsafe fn wrap_factory_output(result: HRESULT, output: *mut *mut c_void) -> HRESULT {
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { wrap_factory(raw) };
    unsafe { *output = wrapped };
    result
}

pub(super) unsafe extern "system" fn create_factory_hook(
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let original = unsafe { original_factory_0() };
    let result = unsafe { original(riid, output) };
    unsafe { wrap_factory_output(result, output) }
}

pub(super) unsafe extern "system" fn create_factory1_hook(
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let original = unsafe { original_factory_1() };
    let result = unsafe { original(riid, output) };
    unsafe { wrap_factory_output(result, output) }
}

pub(super) unsafe extern "system" fn create_factory2_hook(
    flags: u32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let original = unsafe { original_factory_2() };
    let result = unsafe { original(flags, riid, output) };
    unsafe { wrap_factory_output(result, output) }
}

fn desc_from_swap_chain(desc: &DXGI_SWAP_CHAIN_DESC) -> md::SwapchainDesc {
    md::SwapchainDesc {
        width: desc.BufferDesc.Width,
        height: desc.BufferDesc.Height,
        format: desc.BufferDesc.Format.0 as u32,
        stereo: false,
        sample_count: desc.SampleDesc.Count,
        sample_quality: desc.SampleDesc.Quality,
        buffer_usage: desc.BufferUsage.0,
        buffer_count: desc.BufferCount,
        scaling: 0,
        swap_effect: desc.SwapEffect.0 as u32,
        alpha_mode: DXGI_ALPHA_MODE(0).0 as u32,
        flags: desc.Flags,
    }
}

fn desc_from_swap_chain1(desc: &DXGI_SWAP_CHAIN_DESC1) -> md::SwapchainDesc {
    md::SwapchainDesc {
        width: desc.Width,
        height: desc.Height,
        format: desc.Format.0 as u32,
        stereo: desc.Stereo.as_bool(),
        sample_count: desc.SampleDesc.Count,
        sample_quality: desc.SampleDesc.Quality,
        buffer_usage: desc.BufferUsage.0,
        buffer_count: desc.BufferCount,
        scaling: desc.Scaling.0 as u32,
        swap_effect: desc.SwapEffect.0 as u32,
        alpha_mode: desc.AlphaMode.0 as u32,
        flags: desc.Flags,
    }
}

fn swapchain_table() -> Vec<usize> {
    let slots = swapchain_table_length();
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(IDXGISwapChain_Vtbl, Present) / 8] =
        swapchain_present as *const () as usize;
    table[std::mem::offset_of!(IDXGISwapChain_Vtbl, GetBuffer) / 8] =
        swapchain_get_buffer as *const () as usize;
    table[std::mem::offset_of!(IDXGISwapChain_Vtbl, ResizeBuffers) / 8] =
        swapchain_resize_buffers as *const () as usize;
    table[std::mem::offset_of!(IDXGISwapChain1_Vtbl, Present1) / 8] =
        swapchain_present1 as *const () as usize;
    table[std::mem::offset_of!(IDXGISwapChain3_Vtbl, ResizeBuffers1) / 8] =
        swapchain_resize_buffers1 as *const () as usize;
    set_common(&mut table);
    table
}

unsafe fn wrap_swapchain_locked(
    guard: &mut State,
    raw: *mut c_void,
    desc: md::SwapchainDesc,
    device_inner: usize,
) -> *mut c_void {
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Swapchain {
        id: object,
        swapchain: desc,
    });
    guard.dxgi.swapchains.insert(
        id,
        LiveSwapchain {
            desc,
            buffer_count: desc.buffer_count.max(1),
            next_index: 0,
            buffers: BTreeMap::new(),
            device_inner,
        },
    );
    guard.mode = super::FrameMode::Present;
    let table = swapchain_table();
    unsafe { wrap_object(raw, Kind::Swapchain, id, table) }
}

unsafe fn finish_swapchain(
    result: HRESULT,
    output: *mut *mut c_void,
    desc: md::SwapchainDesc,
    owner: crate::windows::d3d11::DeviceOwner,
    device_inner: usize,
) -> HRESULT {
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    match owner {
        crate::windows::d3d11::DeviceOwner::Captured => {
            let wrapped = unsafe { crate::windows::d3d11::wrap_factory_swapchain(raw, desc) };
            unsafe { *output = wrapped };
            return result;
        }
        crate::windows::d3d11::DeviceOwner::Foreign => return result,
        crate::windows::d3d11::DeviceOwner::None => {}
    }
    let wrapped = {
        let mut guard = state();
        if guard.finished {
            Some(unsafe { wrap_object(raw, Kind::Swapchain, 0, swapchain_table()) })
        } else {
            Some(unsafe { wrap_swapchain_locked(&mut guard, raw, desc, device_inner) })
        }
    };
    if let Some(wrapped) = wrapped {
        unsafe { *output = wrapped };
    }
    result
}

unsafe fn swapchain_owner(device: *mut c_void) -> crate::windows::d3d11::DeviceOwner {
    let owner = crate::windows::d3d11::device_owner(device);
    if matches!(owner, crate::windows::d3d11::DeviceOwner::None) {
        let raw = unwrap_object_pointer(device);
        if let Some(child) =
            unsafe { super::raw_query_interface_object(raw, &ID3D12DeviceChild::IID) }
        {
            let child = unsafe { ID3D12DeviceChild::from_raw(child) };
            let mut parent: Option<ID3D12Device> = None;
            if unsafe { child.GetDevice(&mut parent) }.is_ok()
                && let Some(parent) = parent
                && crate::windows::d3d11::is_foreign_device(Interface::as_raw(&parent))
            {
                return crate::windows::d3d11::DeviceOwner::Foreign;
            }
        }
    }
    owner
}

unsafe extern "system" fn factory_create_swap_chain(
    this: *mut c_void,
    device: *mut c_void,
    desc: *const DXGI_SWAP_CHAIN_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let owner = unsafe { swapchain_owner(device) };
    let device = unwrap_object_pointer(device);
    let device_inner = device as usize;
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory_Vtbl) };
    let result = unsafe { (vtable.CreateSwapChain)(wrapper.inner, device, desc, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let model = desc_from_swap_chain(unsafe { &*desc });
    unsafe { finish_swapchain(result, output, model, owner, device_inner) }
}

unsafe extern "system" fn factory_create_swap_chain_for_hwnd(
    this: *mut c_void,
    device: *mut c_void,
    hwnd: HWND,
    desc: *const DXGI_SWAP_CHAIN_DESC1,
    fullscreen: *const DXGI_SWAP_CHAIN_FULLSCREEN_DESC,
    restrict: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let owner = unsafe { swapchain_owner(device) };
    let device = unwrap_object_pointer(device);
    let device_inner = device as usize;
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory2_Vtbl) };
    let result = unsafe {
        (vtable.CreateSwapChainForHwnd)(
            wrapper.inner,
            device,
            hwnd,
            desc,
            fullscreen,
            restrict,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let model = desc_from_swap_chain1(unsafe { &*desc });
    unsafe { finish_swapchain(result, output, model, owner, device_inner) }
}

unsafe extern "system" fn factory_create_swap_chain_for_composition(
    this: *mut c_void,
    device: *mut c_void,
    desc: *const DXGI_SWAP_CHAIN_DESC1,
    restrict: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let owner = unsafe { swapchain_owner(device) };
    let device = unwrap_object_pointer(device);
    let device_inner = device as usize;
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIFactory2_Vtbl) };
    let result = unsafe {
        (vtable.CreateSwapChainForComposition)(wrapper.inner, device, desc, restrict, output)
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let model = desc_from_swap_chain1(unsafe { &*desc });
    unsafe { finish_swapchain(result, output, model, owner, device_inner) }
}

unsafe fn query_resource(raw: *mut c_void) -> Result<ID3D12Resource, String> {
    let vtable = unsafe { *(raw as *const *const usize) };
    let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(*vtable) };
    let mut resource = std::ptr::null_mut();
    let result = unsafe { query(raw, &ID3D12Resource::IID, &mut resource) };
    if result.0 < 0 || resource.is_null() {
        return Err(format!(
            "swap chain buffer did not expose ID3D12Resource: 0x{:08x}",
            result.0
        ));
    }
    Ok(unsafe { ID3D12Resource::from_raw(resource) })
}

unsafe fn swapchain_buffer_desc(raw: *mut c_void) -> Result<md::ResourceDesc, String> {
    let resource = unsafe { query_resource(raw)? };
    let desc = unsafe { resource.GetDesc() };
    drop(resource);
    let properties = resource::heap_properties(md::HeapType::Default);
    resource::resource_from_windows(
        &desc,
        &properties,
        windows::Win32::Graphics::Direct3D12::D3D12_HEAP_FLAG_NONE,
        windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATES(0),
        None,
        md::ResourcePlacement::Committed,
    )
}

unsafe fn ensure_swapchain_buffer(
    guard: &mut State,
    wrapper: &Wrapper,
    index: u32,
) -> Result<(u32, *mut c_void), String> {
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl) };
    let mut raw = std::ptr::null_mut();
    let result =
        unsafe { (vtable.GetBuffer)(wrapper.inner, index, &ID3D12Resource::IID, &mut raw) };
    if result.0 < 0 || raw.is_null() {
        return Err(format!(
            "swap chain GetBuffer({index}) failed with 0x{:08x}",
            result.0
        ));
    }
    let desc = unsafe { swapchain_buffer_desc(raw) }?;
    let (id, wrapped) = unsafe { register_resource(guard, raw, desc, true, false, None) };
    if let Some(swapchain) = guard.dxgi.swapchains.get_mut(&wrapper.object_id) {
        swapchain.buffers.insert(index, id);
    }
    Ok((id, wrapped))
}

unsafe extern "system" fn swapchain_get_buffer(
    this: *mut c_void,
    index: u32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl) };
    let result = unsafe { (vtable.GetBuffer)(wrapper.inner, index, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = {
        let mut guard = state();
        if guard.finished {
            Some(unsafe { wrap_resource_handle(raw, 0) })
        } else {
            let existing = guard
                .dxgi
                .swapchains
                .get(&wrapper.object_id)
                .and_then(|swapchain| swapchain.buffers.get(&index).copied());
            if let Some(id) = existing {
                Some(unsafe { wrap_resource_handle(raw, id) })
            } else {
                let desc = match unsafe { swapchain_buffer_desc(raw) } {
                    Ok(desc) => desc,
                    Err(message) => {
                        drop(guard);
                        abort_capture(&message);
                    }
                };
                let (id, wrapped) =
                    unsafe { register_resource(&mut guard, raw, desc, true, false, None) };
                if let Some(swapchain) = guard.dxgi.swapchains.get_mut(&wrapper.object_id) {
                    swapchain.buffers.insert(index, id);
                }
                Some(wrapped)
            }
        }
    };
    if let Some(wrapped) = wrapped {
        unsafe { *output = wrapped };
    }
    result
}

unsafe fn release_swapchain_buffers(wrapper: &Wrapper) {
    let removed: Vec<u32> = {
        let guard = state();
        if guard.finished {
            return;
        }
        guard
            .dxgi
            .swapchains
            .get(&wrapper.object_id)
            .map(|swapchain| swapchain.buffers.values().copied().collect())
            .unwrap_or_default()
    };
    if removed.is_empty() {
        return;
    }
    let mut guard = state();
    if guard.finished {
        return;
    }
    if let Err(message) = wait_all_queues_idle(&mut guard) {
        drop(guard);
        abort_capture(&message);
    }
    for id in removed {
        guard.remove_live_resource(id);
    }
    if let Some(swapchain) = guard.dxgi.swapchains.get_mut(&wrapper.object_id) {
        swapchain.buffers.clear();
    }
}

unsafe extern "system" fn swapchain_present(
    this: *mut c_void,
    sync_interval: u32,
    flags: DXGI_PRESENT,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe {
        perform_present(wrapper, sync_interval, flags.0, || {
            let vtable = &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl);
            (vtable.Present)(wrapper.inner, sync_interval, flags)
        })
    }
}

unsafe extern "system" fn swapchain_present1(
    this: *mut c_void,
    sync_interval: u32,
    flags: DXGI_PRESENT,
    parameters: *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe {
        perform_present(wrapper, sync_interval, flags.0, || {
            let vtable = &**(wrapper.inner as *const *const IDXGISwapChain1_Vtbl);
            (vtable.Present1)(wrapper.inner, sync_interval, flags, parameters)
        })
    }
}

unsafe fn perform_present(
    wrapper: &Wrapper,
    sync_interval: u32,
    flags: u32,
    original: impl FnOnce() -> HRESULT,
) -> HRESULT {
    let mut pending = None;
    let mut released_buffer = None;
    let mut captured_frame = None;
    {
        let mut guard = state();
        if guard.finished {
            drop(guard);
            return original();
        }
        let device_inner = guard
            .dxgi
            .swapchains
            .get(&wrapper.object_id)
            .map_or(guard.device_inner, |swapchain| swapchain.device_inner);
        super::note_presenting_device(&mut guard, device_inner);
        super::poll_live_trigger(&mut guard);
        let frame = guard.frames + 1;
        let mut failed = false;
        if guard.settings.path.is_some()
            && frame >= guard.settings.first
            && frame <= guard.settings.last
        {
            if guard.active.is_none()
                && let Err(message) = begin_frame(&mut guard, frame)
            {
                super::fail_capture_session(&mut guard, &message);
                failed = true;
            }
            let mut present = None;
            if !failed {
                let index = guard
                    .dxgi
                    .swapchains
                    .get(&wrapper.object_id)
                    .map_or(0, |swapchain| swapchain.next_index);
                let existing = guard
                    .dxgi
                    .swapchains
                    .get(&wrapper.object_id)
                    .and_then(|swapchain| swapchain.buffers.get(&index).copied());
                let image = match existing {
                    Some(id) => Some(id),
                    None => match unsafe { ensure_swapchain_buffer(&mut guard, wrapper, index) } {
                        Ok((id, wrapped)) => {
                            released_buffer = Some(wrapped);
                            Some(id)
                        }
                        Err(message) => {
                            super::fail_capture_session(&mut guard, &message);
                            failed = true;
                            None
                        }
                    },
                };
                if let Some(image) = image {
                    present = Some(md::Present {
                        swapchain: ObjectId::from_raw(wrapper.object_id),
                        image_index: index,
                        image: ObjectId::from_raw(image),
                        sync_interval,
                        flags,
                    });
                }
            }
            if let Some(present) = present {
                match finish_frame(&mut guard, Some(present)) {
                    Ok(value) => {
                        pending = value;
                        captured_frame = Some(frame);
                    }
                    Err(message) => {
                        super::fail_capture_session(&mut guard, &message);
                        failed = true;
                    }
                }
            }
        }
        if !failed {
            guard.frames = frame;
        }
        guard.frame_submissions = 0;
        guard.descriptor_writes.clear();
    }
    if let Some(wrapped) = released_buffer {
        unsafe { raw_release(wrapped) };
    }
    let result = original();
    if result.0 < 0 {
        if let Some(pending) = pending.as_mut() {
            if let Some(record) = super::present_failure_record(result, captured_frame) {
                pending.records.push(record);
            }
        } else {
            super::record_present_failure(result);
        }
    }
    publish_capture(pending);
    if result.0 < 0 {
        return result;
    }
    {
        let mut guard = state();
        if let Some(swapchain) = guard.dxgi.swapchains.get_mut(&wrapper.object_id) {
            swapchain.next_index = (swapchain.next_index + 1) % swapchain.buffer_count.max(1);
        }
    }
    result
}

unsafe extern "system" fn swapchain_resize_buffers(
    this: *mut c_void,
    buffer_count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: DXGI_SWAP_CHAIN_FLAG,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe { release_swapchain_buffers(wrapper) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl) };
    let result = unsafe {
        (vtable.ResizeBuffers)(
            wrapper.inner,
            buffer_count,
            width,
            height,
            format,
            flags.0 as u32,
        )
    };
    if result.0 >= 0 {
        let mut guard = state();
        if let Some(swapchain) = guard.dxgi.swapchains.get_mut(&wrapper.object_id) {
            swapchain.buffer_count = buffer_count.max(1);
            swapchain.next_index = 0;
            swapchain.desc.width = width;
            swapchain.desc.height = height;
            swapchain.desc.format = format.0 as u32;
        }
    }
    result
}

unsafe extern "system" fn swapchain_resize_buffers1(
    this: *mut c_void,
    buffer_count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: DXGI_SWAP_CHAIN_FLAG,
    creation_node_mask: *const u32,
    present_queues: *const *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe { release_swapchain_buffers(wrapper) };
    let mut unwrapped = Vec::new();
    let unwrapped_pointer = if buffer_count != 0 && !present_queues.is_null() {
        for index in 0..buffer_count as usize {
            let pointer = unsafe { *present_queues.add(index) };
            unwrapped.push(unwrap_object_pointer(pointer));
        }
        unwrapped.as_ptr()
    } else {
        present_queues
    };
    let vtable = unsafe {
        &**(wrapper.inner as *const *const windows::Win32::Graphics::Dxgi::IDXGISwapChain3_Vtbl)
    };
    let result = unsafe {
        (vtable.ResizeBuffers1)(
            wrapper.inner,
            buffer_count,
            width,
            height,
            format,
            flags.0 as u32,
            creation_node_mask,
            unwrapped_pointer,
        )
    };
    if result.0 >= 0 {
        let mut guard = state();
        if let Some(swapchain) = guard.dxgi.swapchains.get_mut(&wrapper.object_id) {
            swapchain.buffer_count = buffer_count.max(1);
            swapchain.next_index = 0;
            swapchain.desc.width = width;
            swapchain.desc.height = height;
            swapchain.desc.format = format.0 as u32;
        }
    }
    result
}
