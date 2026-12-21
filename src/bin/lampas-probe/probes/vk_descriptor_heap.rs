use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const DESCRIPTOR_HEAP_EXTENSION: &std::ffi::CStr = c"VK_EXT_descriptor_heap";
const UNTYPED_POINTERS_EXTENSION: &std::ffi::CStr = c"VK_KHR_shader_untyped_pointers";
const NV_RAY_TRACING_EXTENSION: &std::ffi::CStr = c"VK_NV_ray_tracing";
const ROBUSTNESS2_EXTENSION: &std::ffi::CStr = c"VK_EXT_robustness2";
const IMAGE_VIEW_MIN_LOD_EXTENSION: &std::ffi::CStr = c"VK_EXT_image_view_min_lod";
const IMAGE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_001;
const RESOURCE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_002;
const BIND_HEAP_INFO_EXT: i32 = 1_000_135_003;
const PUSH_DATA_INFO_EXT: i32 = 1_000_135_004;
const DESCRIPTOR_SET_AND_BINDING_MAPPING_EXT: i32 = 1_000_135_005;
const SHADER_MAPPING_INFO_EXT: i32 = 1_000_135_006;
const DESCRIPTOR_HEAP_PROPERTIES_EXT: i32 = 1_000_135_008;
const DESCRIPTOR_HEAP_FEATURES_EXT: i32 = 1_000_135_009;
const UNTYPED_POINTERS_FEATURES_KHR: i32 = 1_000_387_000;
const BUFFER_USAGE_DESCRIPTOR_HEAP_BIT_EXT: u32 = 1 << 28;
const PIPELINE_CREATE_2_DESCRIPTOR_HEAP_BIT_EXT: u64 = 1 << 36;
const DESCRIPTOR_TYPE_ACCELERATION_STRUCTURE_NV: i32 = 1_000_165_000;
const SOURCE_CONSTANT_OFFSET: u32 = 0;
const SOURCE_PUSH_DATA: u32 = 5;
const RESOURCE_TYPE_UNIFORM_BUFFER: u32 = 0x20;
const RESOURCE_TYPE_READ_WRITE_STORAGE_BUFFER: u32 = 0x80;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                DestroyWindow(window);
                0
            }
            WM_DESTROY => {
                KEEP_RUNNING.store(false, Ordering::SeqCst);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

struct Window {
    handle: HWND,
}

impl Window {
    fn create() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class_name = wide("lampas-vk-descriptor-heap-probe");
            let class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance as _,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return Err("RegisterClassW failed".to_owned());
            }
            let title = wide("lampas vk descriptor heap probe");
            let handle = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance as _,
                std::ptr::null(),
            );
            if handle.is_null() {
                return Err("CreateWindowExW failed".to_owned());
            }
            let mode = match std::env::var_os("LAMPAS_PROBE_SHOW") {
                Some(_) => SW_SHOWMINNOACTIVE,
                None => SW_HIDE,
            };
            ShowWindow(handle, mode);
            Ok(Self { handle })
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.handle);
        }
    }
}

fn pump_messages() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceAddressRangeRaw {
    address: u64,
    size: u64,
}

#[repr(C)]
struct HostAddressRangeRaw {
    address: *mut c_void,
    size: usize,
}

#[repr(C)]
struct HostAddressRangeConstRaw {
    address: *const c_void,
    size: usize,
}

#[repr(C)]
struct ResourceDescriptorInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    descriptor_type: i32,
    data: *const c_void,
}

#[repr(C)]
struct ImageDescriptorInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    view: *const c_void,
    layout: i32,
}

#[repr(C)]
struct BindHeapInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    heap_range: DeviceAddressRangeRaw,
    reserved_range_offset: u64,
    reserved_range_size: u64,
}

#[repr(C)]
struct PushDataInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    offset: u32,
    data: HostAddressRangeConstRaw,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ConstantOffsetRaw {
    heap_offset: u32,
    heap_array_stride: u32,
    embedded_sampler: *const c_void,
    sampler_heap_offset: u32,
    sampler_heap_array_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
union MappingSourceDataRaw {
    constant_offset: ConstantOffsetRaw,
    push_data_offset: u32,
    raw: [u64; 7],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ShaderMappingRaw {
    s_type: i32,
    p_next: *const c_void,
    descriptor_set: u32,
    first_binding: u32,
    binding_count: u32,
    resource_mask: u32,
    source: u32,
    source_data: MappingSourceDataRaw,
}

#[repr(C)]
struct ShaderMappingInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    mapping_count: u32,
    mappings: *const ShaderMappingRaw,
}

#[repr(C)]
struct DescriptorHeapFeaturesRaw {
    s_type: i32,
    p_next: *mut c_void,
    descriptor_heap: u32,
    descriptor_heap_capture_replay: u32,
}

#[repr(C)]
struct UntypedPointersFeaturesRaw {
    s_type: i32,
    p_next: *mut c_void,
    shader_untyped_pointers: u32,
}

#[repr(C)]
struct BufferDeviceAddressFeaturesRaw {
    s_type: i32,
    p_next: *mut c_void,
    buffer_device_address: u32,
    buffer_device_address_capture_replay: u32,
    buffer_device_address_multi_device: u32,
}

#[repr(C)]
#[derive(Default)]
struct DescriptorHeapPropertiesRaw {
    s_type: i32,
    p_next: *mut c_void,
    sampler_heap_alignment: u64,
    resource_heap_alignment: u64,
    max_sampler_heap_size: u64,
    max_resource_heap_size: u64,
    min_sampler_heap_reserved_range: u64,
    min_sampler_heap_reserved_range_with_embedded: u64,
    min_resource_heap_reserved_range: u64,
    sampler_descriptor_size: u64,
    image_descriptor_size: u64,
    buffer_descriptor_size: u64,
    sampler_descriptor_alignment: u64,
    image_descriptor_alignment: u64,
    buffer_descriptor_alignment: u64,
    max_push_data_size: u64,
    image_capture_replay_opaque_data_size: usize,
    max_descriptor_heap_embedded_samplers: u32,
    sampler_ycbcr_conversion_count: u32,
    sparse_descriptor_heaps: u32,
    protected_descriptor_heaps: u32,
}

type WriteResourceDescriptors = unsafe extern "system" fn(
    vk::Device,
    u32,
    *const ResourceDescriptorInfoRaw,
    *const HostAddressRangeRaw,
) -> vk::Result;
type WriteSamplerDescriptors = unsafe extern "system" fn(
    vk::Device,
    u32,
    *const vk::SamplerCreateInfo<'static>,
    *const HostAddressRangeRaw,
) -> vk::Result;
type CmdBindHeap = unsafe extern "system" fn(vk::CommandBuffer, *const BindHeapInfoRaw);
type CmdPushData = unsafe extern "system" fn(vk::CommandBuffer, *const PushDataInfoRaw);

fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn pack_string(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

fn shader_header(interfaces: &[u32]) -> Vec<u32> {
    const CAPABILITY: u32 = 17;
    const EXTENSION: u32 = 10;
    const MEMORY_MODEL: u32 = 14;
    const ENTRY_POINT: u32 = 15;
    const EXECUTION_MODE: u32 = 16;

    let mut words = vec![0x0723_0203, 0x0001_0600, 0, 100, 0];
    words.extend(inst(CAPABILITY, &[1]));
    words.extend(inst(CAPABILITY, &[4473]));
    words.extend(inst(CAPABILITY, &[5128]));
    words.extend(inst(EXTENSION, &pack_string("SPV_KHR_untyped_pointers")));
    words.extend(inst(EXTENSION, &pack_string("SPV_EXT_descriptor_heap")));
    words.extend(inst(MEMORY_MODEL, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_string("main"));
    entry.extend_from_slice(interfaces);
    words.extend(inst(ENTRY_POINT, &entry));
    words.extend(inst(EXECUTION_MODE, &[1, 17, 1, 1, 1]));
    words
}

fn untyped_heap_shader() -> Vec<u32> {
    const TYPE_VOID: u32 = 19;
    const TYPE_INT: u32 = 21;
    const TYPE_STRUCT: u32 = 30;
    const TYPE_RUNTIME_ARRAY: u32 = 29;
    const TYPE_FUNCTION: u32 = 33;
    const CONSTANT: u32 = 43;
    const FUNCTION: u32 = 54;
    const FUNCTION_END: u32 = 56;
    const LOAD: u32 = 61;
    const STORE: u32 = 62;
    const DECORATE: u32 = 71;
    const MEMBER_DECORATE: u32 = 72;
    const DECORATE_ID: u32 = 332;
    const IADD: u32 = 128;
    const LABEL: u32 = 248;
    const RETURN: u32 = 253;
    const TYPE_UNTYPED_POINTER: u32 = 4417;
    const UNTYPED_VARIABLE: u32 = 4418;
    const UNTYPED_ACCESS_CHAIN: u32 = 4419;
    const TYPE_BUFFER: u32 = 5115;
    const BUFFER_POINTER: u32 = 5119;
    const ARRAY_STRIDE_ID_EXT: u32 = 5124;
    const CONSTANT_SIZE_OF_EXT: u32 = 5129;

    let mut words = shader_header(&[10]);
    words.extend(inst(DECORATE, &[11, 2]));
    words.extend(inst(MEMBER_DECORATE, &[11, 0, 35, 0]));
    words.extend(inst(DECORATE, &[10, 11, 5123]));
    words.extend(inst(DECORATE_ID, &[9, ARRAY_STRIDE_ID_EXT, 22]));
    words.extend(inst(TYPE_VOID, &[2]));
    words.extend(inst(TYPE_INT, &[3, 32, 0]));
    words.extend(inst(CONSTANT, &[3, 4, 0]));
    words.extend(inst(CONSTANT, &[3, 5, 1]));
    words.extend(inst(TYPE_UNTYPED_POINTER, &[6, 0]));
    words.extend(inst(TYPE_UNTYPED_POINTER, &[7, 12]));
    words.extend(inst(TYPE_BUFFER, &[8, 12]));
    words.extend(inst(CONSTANT_SIZE_OF_EXT, &[3, 22, 8]));
    words.extend(inst(TYPE_RUNTIME_ARRAY, &[9, 8]));
    words.extend(inst(UNTYPED_VARIABLE, &[6, 10, 0]));
    words.extend(inst(TYPE_STRUCT, &[11, 3]));
    words.extend(inst(TYPE_FUNCTION, &[12, 2]));
    words.extend(inst(FUNCTION, &[2, 1, 0, 12]));
    words.extend(inst(LABEL, &[13]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 14, 9, 10, 5]));
    words.extend(inst(BUFFER_POINTER, &[7, 15, 14]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[7, 16, 11, 15, 4]));
    words.extend(inst(LOAD, &[3, 17, 16]));
    words.extend(inst(IADD, &[3, 18, 17, 5]));
    words.extend(inst(STORE, &[16, 18]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 19, 9, 10, 4]));
    words.extend(inst(BUFFER_POINTER, &[7, 20, 19]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[7, 21, 11, 20, 4]));
    words.extend(inst(STORE, &[21, 18]));
    words.extend(inst(RETURN, &[]));
    words.extend(inst(FUNCTION_END, &[]));
    words
}

fn untyped_image_shader(buffer_index: u32) -> Vec<u32> {
    const TYPE_VOID: u32 = 19;
    const TYPE_INT: u32 = 21;
    const TYPE_FLOAT: u32 = 22;
    const TYPE_VECTOR: u32 = 23;
    const TYPE_IMAGE: u32 = 25;
    const TYPE_SAMPLER: u32 = 26;
    const TYPE_SAMPLED_IMAGE: u32 = 27;
    const TYPE_RUNTIME_ARRAY: u32 = 29;
    const TYPE_STRUCT: u32 = 30;
    const TYPE_FUNCTION: u32 = 33;
    const CONSTANT: u32 = 43;
    const CONSTANT_COMPOSITE: u32 = 44;
    const FUNCTION: u32 = 54;
    const FUNCTION_END: u32 = 56;
    const LOAD: u32 = 61;
    const STORE: u32 = 62;
    const DECORATE: u32 = 71;
    const COMPOSITE_EXTRACT: u32 = 81;
    const SAMPLED_IMAGE: u32 = 86;
    const IMAGE_SAMPLE_EXPLICIT_LOD: u32 = 88;
    const CONVERT_F_TO_U: u32 = 109;
    const IADD: u32 = 128;
    const FMUL: u32 = 133;
    const LABEL: u32 = 248;
    const RETURN: u32 = 253;
    const DECORATE_ID: u32 = 332;
    const TYPE_UNTYPED_POINTER: u32 = 4417;
    const UNTYPED_VARIABLE: u32 = 4418;
    const UNTYPED_ACCESS_CHAIN: u32 = 4419;
    const TYPE_BUFFER: u32 = 5115;
    const BUFFER_POINTER: u32 = 5119;
    const ARRAY_STRIDE_ID_EXT: u32 = 5124;
    const CONSTANT_SIZE_OF_EXT: u32 = 5129;

    let mut words = shader_header(&[10, 11]);
    words.extend(inst(DECORATE, &[10, 11, 5123]));
    words.extend(inst(DECORATE, &[11, 11, 5122]));
    words.extend(inst(DECORATE_ID, &[9, ARRAY_STRIDE_ID_EXT, 26]));
    words.extend(inst(DECORATE_ID, &[15, ARRAY_STRIDE_ID_EXT, 27]));
    words.extend(inst(DECORATE_ID, &[17, ARRAY_STRIDE_ID_EXT, 28]));
    words.extend(inst(TYPE_VOID, &[2]));
    words.extend(inst(TYPE_INT, &[3, 32, 0]));
    words.extend(inst(CONSTANT, &[3, 4, 0]));
    words.extend(inst(CONSTANT, &[3, 5, 1]));
    words.extend(inst(CONSTANT, &[3, 30, buffer_index]));
    words.extend(inst(CONSTANT, &[3, 31, buffer_index + 1]));
    words.extend(inst(TYPE_FLOAT, &[19, 32]));
    words.extend(inst(TYPE_VECTOR, &[20, 19, 4]));
    words.extend(inst(TYPE_VECTOR, &[21, 19, 2]));
    words.extend(inst(CONSTANT, &[19, 22, 0.5f32.to_bits()]));
    words.extend(inst(CONSTANT, &[19, 23, 0u32]));
    words.extend(inst(CONSTANT, &[19, 24, 255.0f32.to_bits()]));
    words.extend(inst(CONSTANT_COMPOSITE, &[21, 25, 22, 22]));
    words.extend(inst(TYPE_UNTYPED_POINTER, &[6, 0]));
    words.extend(inst(TYPE_UNTYPED_POINTER, &[7, 12]));
    words.extend(inst(TYPE_BUFFER, &[8, 12]));
    words.extend(inst(CONSTANT_SIZE_OF_EXT, &[3, 26, 8]));
    words.extend(inst(TYPE_RUNTIME_ARRAY, &[9, 8]));
    words.extend(inst(TYPE_IMAGE, &[14, 19, 1, 0, 0, 0, 1, 0]));
    words.extend(inst(CONSTANT_SIZE_OF_EXT, &[3, 27, 14]));
    words.extend(inst(TYPE_RUNTIME_ARRAY, &[15, 14]));
    words.extend(inst(TYPE_SAMPLER, &[16]));
    words.extend(inst(CONSTANT_SIZE_OF_EXT, &[3, 28, 16]));
    words.extend(inst(TYPE_RUNTIME_ARRAY, &[17, 16]));
    words.extend(inst(TYPE_SAMPLED_IMAGE, &[18, 14]));
    words.extend(inst(TYPE_STRUCT, &[12, 3]));
    words.extend(inst(TYPE_FUNCTION, &[29, 2]));
    words.extend(inst(UNTYPED_VARIABLE, &[6, 10, 0]));
    words.extend(inst(UNTYPED_VARIABLE, &[6, 11, 0]));
    words.extend(inst(FUNCTION, &[2, 1, 0, 29]));
    words.extend(inst(LABEL, &[13]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 32, 15, 10, 4]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 33, 17, 11, 4]));
    words.extend(inst(LOAD, &[16, 34, 33]));
    words.extend(inst(LOAD, &[14, 35, 32]));
    words.extend(inst(SAMPLED_IMAGE, &[18, 36, 35, 34]));
    words.extend(inst(IMAGE_SAMPLE_EXPLICIT_LOD, &[20, 37, 36, 25, 2, 23]));
    words.extend(inst(COMPOSITE_EXTRACT, &[19, 38, 37, 0]));
    words.extend(inst(FMUL, &[19, 39, 38, 24]));
    words.extend(inst(CONVERT_F_TO_U, &[3, 40, 39]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 41, 9, 10, 30]));
    words.extend(inst(BUFFER_POINTER, &[7, 42, 41]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[7, 43, 12, 42, 4]));
    words.extend(inst(LOAD, &[3, 44, 43]));
    words.extend(inst(IADD, &[3, 48, 44, 40]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 45, 9, 10, 31]));
    words.extend(inst(BUFFER_POINTER, &[7, 46, 45]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[7, 47, 12, 46, 4]));
    words.extend(inst(STORE, &[47, 48]));
    words.extend(inst(RETURN, &[]));
    words.extend(inst(FUNCTION_END, &[]));
    words
}

fn untyped_pushdata_shader() -> Vec<u32> {
    const WORDS: &[u32] = &[
        119734787, 67072, 524299, 24, 0, 131089, 1, 393227, 1, 1280527431, 1685353262, 808793134,
        0, 196622, 0, 1, 458767, 5, 4, 1852399981, 0, 9, 14, 393232, 4, 17, 1, 1, 1, 196611, 2,
        460, 262149, 4, 1852399981, 0, 196613, 7, 7632207, 327686, 7, 0, 1970037110, 101, 262149,
        9, 1651799407, 26229, 262149, 12, 1634885968, 29549, 327686, 12, 0, 1970037110, 101,
        262149, 14, 1634886000, 29549, 196679, 7, 2, 327752, 7, 0, 35, 0, 262215, 9, 33, 1, 262215,
        9, 34, 0, 196679, 12, 2, 327752, 12, 0, 35, 0, 262215, 14, 33, 0, 262215, 14, 34, 0,
        131091, 2, 196641, 3, 2, 262165, 6, 32, 0, 196638, 7, 6, 262176, 8, 12, 7, 262203, 8, 9,
        12, 262165, 10, 32, 1, 262187, 10, 11, 0, 196638, 12, 6, 262176, 13, 2, 12, 262203, 13, 14,
        2, 262176, 15, 2, 6, 262187, 6, 18, 1, 262176, 20, 12, 6, 262167, 22, 6, 3, 393260, 22, 23,
        18, 18, 18, 327734, 2, 4, 0, 3, 131320, 5, 327745, 15, 16, 14, 11, 262205, 6, 17, 16,
        327808, 6, 19, 17, 18, 327745, 20, 21, 9, 11, 196670, 21, 19, 65789, 65592,
    ];
    WORDS.to_vec()
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    properties: DescriptorHeapPropertiesRaw,
    nv_ray_tracing: bool,
    robustness2: bool,
    image_view_min_lod: bool,
}

fn extension_names(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<Vec<std::ffi::CString>, String> {
    let properties = unsafe { instance.enumerate_device_extension_properties(physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    Ok(properties
        .into_iter()
        .map(|property| {
            unsafe { std::ffi::CStr::from_ptr(property.extension_name.as_ptr()) }.to_owned()
        })
        .collect())
}

fn query_features(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<(DescriptorHeapFeaturesRaw, UntypedPointersFeaturesRaw), String> {
    let mut descriptor_heap = DescriptorHeapFeaturesRaw {
        s_type: DESCRIPTOR_HEAP_FEATURES_EXT,
        p_next: std::ptr::null_mut(),
        descriptor_heap: 0,
        descriptor_heap_capture_replay: 0,
    };
    let mut untyped = UntypedPointersFeaturesRaw {
        s_type: UNTYPED_POINTERS_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        shader_untyped_pointers: 0,
    };
    let mut bda = BufferDeviceAddressFeaturesRaw {
        s_type: vk::StructureType::PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES.as_raw(),
        p_next: std::ptr::null_mut(),
        buffer_device_address: 0,
        buffer_device_address_capture_replay: 0,
        buffer_device_address_multi_device: 0,
    };
    untyped.p_next = (&mut bda as *mut BufferDeviceAddressFeaturesRaw).cast();
    descriptor_heap.p_next = (&mut untyped as *mut UntypedPointersFeaturesRaw).cast();
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut descriptor_heap as *mut DescriptorHeapFeaturesRaw).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    Ok((descriptor_heap, untyped))
}

fn query_properties(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> DescriptorHeapPropertiesRaw {
    let mut properties = DescriptorHeapPropertiesRaw {
        s_type: DESCRIPTOR_HEAP_PROPERTIES_EXT,
        ..Default::default()
    };
    let mut properties2 = vk::PhysicalDeviceProperties2 {
        p_next: (&mut properties as *mut DescriptorHeapPropertiesRaw).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_properties2(physical, &mut properties2) };
    properties
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        let extensions = extension_names(instance, physical)?;
        if !extensions
            .iter()
            .any(|name| name.as_c_str() == DESCRIPTOR_HEAP_EXTENSION)
            || !extensions
                .iter()
                .any(|name| name.as_c_str() == UNTYPED_POINTERS_EXTENSION)
        {
            continue;
        }
        let (descriptor_heap, untyped) = query_features(instance, physical)?;
        if descriptor_heap.descriptor_heap == 0 || untyped.shader_untyped_pointers == 0 {
            continue;
        }
        let properties = query_properties(instance, physical);
        if properties.buffer_descriptor_size == 0
            || properties.image_descriptor_size == 0
            || properties.sampler_descriptor_size == 0
        {
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        for (index, family) in families.iter().enumerate() {
            let present = unsafe {
                surface_instance.get_physical_device_surface_support(
                    physical,
                    index as u32,
                    surface,
                )
            }
            .unwrap_or(false);
            if family
                .queue_flags
                .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
                && present
            {
                let nv_ray_tracing = extensions
                    .iter()
                    .any(|name| name.as_c_str() == NV_RAY_TRACING_EXTENSION);
                let robustness2 = extensions
                    .iter()
                    .any(|name| name.as_c_str() == ROBUSTNESS2_EXTENSION);
                let image_view_min_lod = extensions
                    .iter()
                    .any(|name| name.as_c_str() == IMAGE_VIEW_MIN_LOD_EXTENSION);
                return Ok(Found {
                    physical,
                    queue_family: index as u32,
                    properties,
                    nv_ray_tracing,
                    robustness2,
                    image_view_min_lod,
                });
            }
        }
    }
    Err(
        "descriptor_heap unsupported: no physical device supports VK_EXT_descriptor_heap with untyped pointers and a present queue"
            .to_owned(),
    )
}

fn align_up(value: u64, alignment: u64) -> u64 {
    value.div_ceil(alignment.max(1)) * alignment.max(1)
}

fn find_memory_type(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    requirements: &vk::MemoryRequirements,
    flags: vk::MemoryPropertyFlags,
) -> Result<u32, String> {
    let properties = unsafe { instance.get_physical_device_memory_properties(physical) };
    (0..properties.memory_type_count)
        .find(|index| {
            requirements.memory_type_bits & (1 << index) != 0
                && properties.memory_types[*index as usize]
                    .property_flags
                    .contains(flags)
        })
        .ok_or_else(|| format!("no memory type for flags {:#x}", flags.as_raw()))
}

fn allocate_buffer(
    device: &ash::Device,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    size: u64,
    usage: vk::BufferUsageFlags,
    properties: vk::MemoryPropertyFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory), String> {
    let info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&info, None) }
        .map_err(|error| format!("create buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(instance, physical, &requirements, properties)?;
    let device_address =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let mut allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type);
    if usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS) {
        allocation.p_next = (&device_address as *const vk::MemoryAllocateFlagsInfo<'_>).cast();
    }
    let memory = unsafe { device.allocate_memory(&allocation, None) }
        .map_err(|error| format!("allocate memory: {error}"))?;
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind buffer memory: {error}"))?;
    Ok((buffer, memory))
}

fn allocate_image(
    device: &ash::Device,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    extent: u32,
    format: vk::Format,
    usage: vk::ImageUsageFlags,
) -> Result<(vk::Image, vk::DeviceMemory), String> {
    let info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: extent,
            height: extent,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let image = unsafe { device.create_image(&info, None) }
        .map_err(|error| format!("create image: {error}"))?;
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type),
            None,
        )
    }
    .map_err(|error| format!("allocate image memory: {error}"))?;
    unsafe { device.bind_image_memory(image, memory, 0) }
        .map_err(|error| format!("bind image memory: {error}"))?;
    Ok((image, memory))
}

fn create_compute_pipeline(
    device: &ash::Device,
    spirv: &[u32],
    mapping: Option<&ShaderMappingInfoRaw>,
) -> Result<vk::Pipeline, String> {
    let module_create = vk::ShaderModuleCreateInfo::default().code(spirv);
    let shader = unsafe { device.create_shader_module(&module_create, None) }
        .map_err(|error| format!("shader module: {error}"))?;
    let mut flags2 = vk::PipelineCreateFlags2CreateInfoKHR::default().flags(
        vk::PipelineCreateFlags2KHR::from_raw(PIPELINE_CREATE_2_DESCRIPTOR_HEAP_BIT_EXT),
    );
    let mut stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(shader)
        .name(c"main");
    if let Some(mapping) = mapping {
        stage.p_next = (mapping as *const ShaderMappingInfoRaw).cast();
    }
    let pipeline_create = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(vk::PipelineLayout::null())
        .push_next(&mut flags2);
    let pipeline = unsafe {
        device
            .create_compute_pipelines(vk::PipelineCache::null(), &[pipeline_create], None)
            .map_err(|(_, error)| format!("compute pipeline: {error}"))?
    }[0];
    unsafe { device.destroy_shader_module(shader, None) };
    Ok(pipeline)
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-descriptor-heap-probe")
        .api_version(vk::make_api_version(0, 1, 4, 0));
    let available: Vec<vk::ExtensionProperties> = unsafe {
        entry
            .enumerate_instance_extension_properties(None)
            .map_err(|error| format!("instance extensions: {error}"))?
    };
    let headless_supported = available.iter().any(|entry| {
        let name = unsafe { std::ffi::CStr::from_ptr(entry.extension_name.as_ptr()) };
        name == ash::ext::headless_surface::NAME
    });
    let instance_extensions = match headless_supported {
        true => vec![
            ash::khr::surface::NAME.as_ptr(),
            ash::ext::headless_surface::NAME.as_ptr(),
        ],
        false => vec![
            ash::khr::surface::NAME.as_ptr(),
            ash::khr::win32_surface::NAME.as_ptr(),
        ],
    };
    let create = vk::InstanceCreateInfo::default()
        .application_info(&application)
        .enabled_extension_names(&instance_extensions);
    let instance = unsafe { entry.create_instance(&create, None) }
        .map_err(|error| format!("vkCreateInstance: {error}"))?;
    let surface_instance = ash::khr::surface::Instance::new(&entry, &instance);
    let surface = match headless_supported {
        true => {
            let headless = ash::ext::headless_surface::Instance::new(&entry, &instance);
            let surface_create = vk::HeadlessSurfaceCreateInfoEXT::default();
            unsafe { headless.create_headless_surface(&surface_create, None) }
                .map_err(|error| format!("vkCreateHeadlessSurfaceEXT: {error}"))?
        }
        false => {
            let win32 = ash::khr::win32_surface::Instance::new(&entry, &instance);
            let surface_create = vk::Win32SurfaceCreateInfoKHR::default()
                .hinstance(unsafe { GetModuleHandleW(std::ptr::null()) } as _)
                .hwnd(window.handle as _);
            unsafe { win32.create_win32_surface(&surface_create, None) }
                .map_err(|error| format!("vkCreateWin32SurfaceKHR: {error}"))?
        }
    };
    let found = find_physical(&instance, &surface_instance, surface)?;
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let mut robustness2 = vk::PhysicalDeviceRobustness2FeaturesEXT::default().null_descriptor(true);
    let mut image_view_min_lod =
        vk::PhysicalDeviceImageViewMinLodFeaturesEXT::default().min_lod(found.image_view_min_lod);
    if found.image_view_min_lod && found.robustness2 {
        image_view_min_lod.p_next =
            (&mut robustness2 as *mut vk::PhysicalDeviceRobustness2FeaturesEXT<'_>).cast();
    }
    let mut bda = BufferDeviceAddressFeaturesRaw {
        s_type: vk::StructureType::PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES.as_raw(),
        p_next: if found.image_view_min_lod {
            (&mut image_view_min_lod as *mut vk::PhysicalDeviceImageViewMinLodFeaturesEXT<'_>)
                .cast()
        } else if found.robustness2 {
            (&mut robustness2 as *mut vk::PhysicalDeviceRobustness2FeaturesEXT<'_>).cast()
        } else {
            std::ptr::null_mut()
        },
        buffer_device_address: 1,
        buffer_device_address_capture_replay: 0,
        buffer_device_address_multi_device: 0,
    };
    let mut untyped = UntypedPointersFeaturesRaw {
        s_type: UNTYPED_POINTERS_FEATURES_KHR,
        p_next: (&mut bda as *mut BufferDeviceAddressFeaturesRaw).cast(),
        shader_untyped_pointers: 1,
    };
    let descriptor_heap = DescriptorHeapFeaturesRaw {
        s_type: DESCRIPTOR_HEAP_FEATURES_EXT,
        p_next: (&mut untyped as *mut UntypedPointersFeaturesRaw).cast(),
        descriptor_heap: 1,
        descriptor_heap_capture_replay: 0,
    };
    let mut device_extensions = vec![
        ash::khr::swapchain::NAME.as_ptr(),
        DESCRIPTOR_HEAP_EXTENSION.as_ptr(),
        UNTYPED_POINTERS_EXTENSION.as_ptr(),
    ];
    if found.nv_ray_tracing {
        device_extensions.push(NV_RAY_TRACING_EXTENSION.as_ptr());
    }
    if found.robustness2 {
        device_extensions.push(ROBUSTNESS2_EXTENSION.as_ptr());
    }
    if found.image_view_min_lod {
        device_extensions.push(IMAGE_VIEW_MIN_LOD_EXTENSION.as_ptr());
    }
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions);
    device_create.p_next = (&descriptor_heap as *const DescriptorHeapFeaturesRaw).cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(found.physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats.first().copied().unwrap_or(vk::SurfaceFormatKHR {
        format: vk::Format::B8G8R8A8_UNORM,
        color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
    });
    let surface_create = vk::SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(2)
        .image_format(format.format)
        .image_color_space(format.color_space)
        .image_extent(vk::Extent2D {
            width: 64,
            height: 64,
        })
        .image_array_layers(1)
        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(vk::PresentModeKHR::FIFO)
        .clipped(true);
    let swapchain = unsafe { swapchain_device.create_swapchain(&surface_create, None) }
        .map_err(|error| format!("vkCreateSwapchainKHR: {error}"))?;
    let images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let mut views = Vec::new();
    for image in &images {
        let view_create = vk::ImageViewCreateInfo::default()
            .image(*image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format.format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        views.push(
            unsafe { device.create_image_view(&view_create, None) }
                .map_err(|error| format!("image view: {error}"))?,
        );
    }

    let attachment = vk::AttachmentDescription::default()
        .format(format.format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::PRESENT_SRC_KHR);
    let attachments = [attachment];
    let color_reference = vk::AttachmentReference::default()
        .attachment(0)
        .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
    let color_references = [color_reference];
    let subpass = vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&color_references);
    let subpasses = [subpass];
    let pass_create = vk::RenderPassCreateInfo::default()
        .attachments(&attachments)
        .subpasses(&subpasses);
    let render_pass = unsafe { device.create_render_pass(&pass_create, None) }
        .map_err(|error| format!("render pass: {error}"))?;
    let mut framebuffers = Vec::new();
    for view in &views {
        let view_attachments = [*view];
        let framebuffer_create = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(&view_attachments)
            .width(64)
            .height(64)
            .layers(1);
        framebuffers.push(
            unsafe { device.create_framebuffer(&framebuffer_create, None) }
                .map_err(|error| format!("framebuffer: {error}"))?,
        );
    }

    let properties = &found.properties;
    let heap_usage = vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
        | vk::BufferUsageFlags::from_raw(BUFFER_USAGE_DESCRIPTOR_HEAP_BIT_EXT);
    let host_visible =
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let storage_usage = vk::BufferUsageFlags::STORAGE_BUFFER
        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
        | vk::BufferUsageFlags::TRANSFER_SRC
        | vk::BufferUsageFlags::TRANSFER_DST;
    let device_local = vk::MemoryPropertyFlags::DEVICE_LOCAL;

    let resource_alignment = properties.resource_heap_alignment.max(1);
    let resource_reserved = properties.min_resource_heap_reserved_range;
    let buffer_size = properties.buffer_descriptor_size;
    let buffer_alignment = properties.buffer_descriptor_alignment.max(1);
    let image_size = properties.image_descriptor_size;
    let sampler_alignment = properties.sampler_heap_alignment.max(1);
    let sampler_reserved = properties.min_sampler_heap_reserved_range;
    let sampler_size = properties.sampler_descriptor_size;

    let mut buffer_offset = image_size.div_ceil(buffer_size) * buffer_size;
    let mut guard = 0u64;
    while buffer_offset % buffer_alignment != 0 {
        buffer_offset += buffer_size;
        guard += 1;
        if guard > 4096 {
            return Err(
                "descriptor heap buffer placement did not find an aligned offset".to_owned(),
            );
        }
    }
    let buffer_index = u32::try_from(buffer_offset / buffer_size)
        .map_err(|_| "buffer index overflows".to_owned())?;

    let heap_size_for = |used: u64, alignment: u64, reserved: u64| {
        align_up(align_up(used, alignment) + reserved, alignment)
    };
    let plain_used = buffer_size * 2;
    let plain_heap_size = heap_size_for(plain_used, resource_alignment, resource_reserved);
    let image_used = buffer_offset + buffer_size * 2;
    let image_heap_size = heap_size_for(image_used, resource_alignment, resource_reserved);
    let mapping_used = buffer_size;
    let mapping_heap_size = heap_size_for(mapping_used, resource_alignment, resource_reserved);
    let sampler_used = sampler_size * 2;
    let sampler_heap_size = heap_size_for(sampler_used, sampler_alignment, sampler_reserved);

    let allocate_heap = |size: u64| {
        allocate_buffer(
            &device,
            &instance,
            found.physical,
            size,
            heap_usage,
            host_visible,
        )
    };
    let (heap_buffer, heap_memory) = allocate_heap(plain_heap_size)?;
    let (image_heap_buffer, image_heap_memory) = allocate_heap(image_heap_size)?;
    let (mapping_heap_buffer, mapping_heap_memory) = allocate_heap(mapping_heap_size)?;
    let (sampler_heap_buffer, sampler_heap_memory) = allocate_heap(sampler_heap_size)?;
    let heap_address = |buffer: vk::Buffer| unsafe {
        device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer))
    };
    let plain_address = heap_address(heap_buffer);
    let image_heap_address = heap_address(image_heap_buffer);
    let mapping_heap_address = heap_address(mapping_heap_buffer);
    let sampler_heap_address = heap_address(sampler_heap_buffer);
    if [
        plain_address,
        image_heap_address,
        mapping_heap_address,
        sampler_heap_address,
    ]
    .contains(&0)
    {
        return Err("descriptor heap buffer has no device address".to_owned());
    }

    let (source_buffer, _source_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        storage_usage,
        device_local,
    )?;
    let (target_buffer, _target_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        storage_usage,
        device_local,
    )?;
    let (input_buffer, _input_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        storage_usage,
        device_local,
    )?;
    let (image_output_buffer, _image_output_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        storage_usage,
        device_local,
    )?;
    let (push_output_buffer, _push_output_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        storage_usage,
        device_local,
    )?;
    let (image_staging_buffer, _image_staging_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        device_local,
    )?;

    let image_format = vk::Format::R8G8B8A8_UNORM;
    let (input_image, _input_image_memory) = allocate_image(
        &device,
        &instance,
        found.physical,
        2,
        image_format,
        vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
    )?;
    let subresource = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let setup_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            None,
        )
    }
    .map_err(|error| format!("setup command pool: {error}"))?;
    let setup_buffer = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(setup_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("setup command buffer: {error}"))?
    .remove(0);
    unsafe {
        device
            .begin_command_buffer(
                setup_buffer,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin setup buffer: {error}"))?;
        device.cmd_fill_buffer(setup_buffer, source_buffer, 0, 4, 41);
        device.cmd_fill_buffer(setup_buffer, target_buffer, 0, 4, 0);
        device.cmd_fill_buffer(setup_buffer, input_buffer, 0, 4, 41);
        device.cmd_fill_buffer(setup_buffer, image_output_buffer, 0, 4, 0);
        device.cmd_fill_buffer(setup_buffer, push_output_buffer, 0, 4, 0);
        device.cmd_fill_buffer(setup_buffer, image_staging_buffer, 0, 16, 0xFF00_80FF);
        let to_transfer = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(input_image)
            .subresource_range(subresource)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
        device.cmd_pipeline_barrier(
            setup_buffer,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            std::slice::from_ref(&to_transfer),
        );
        let staging_barrier = vk::BufferMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .buffer(image_staging_buffer)
            .offset(0)
            .size(16);
        device.cmd_pipeline_barrier(
            setup_buffer,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            std::slice::from_ref(&staging_barrier),
            &[],
        );
        device.cmd_copy_buffer_to_image(
            setup_buffer,
            image_staging_buffer,
            input_image,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &[vk::BufferImageCopy::default()
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .mip_level(0)
                        .base_array_layer(0)
                        .layer_count(1),
                )
                .image_extent(vk::Extent3D {
                    width: 2,
                    height: 2,
                    depth: 1,
                })],
        );
        let to_shader = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(input_image)
            .subresource_range(subresource)
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ);
        device.cmd_pipeline_barrier(
            setup_buffer,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            std::slice::from_ref(&to_shader),
        );
        device
            .end_command_buffer(setup_buffer)
            .map_err(|error| format!("end setup buffer: {error}"))?;
        device
            .queue_submit(
                queue,
                &[vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&setup_buffer))],
                vk::Fence::null(),
            )
            .map_err(|error| format!("setup submit: {error}"))?;
        device
            .queue_wait_idle(queue)
            .map_err(|error| format!("setup wait: {error}"))?;
        device.destroy_command_pool(setup_pool, None);
    }
    let buffer_address = |buffer: vk::Buffer| unsafe {
        device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer))
    };
    let source_address = buffer_address(source_buffer);
    let target_address = buffer_address(target_buffer);
    let input_address = buffer_address(input_buffer);
    let image_output_address = buffer_address(image_output_buffer);
    let push_output_address = buffer_address(push_output_buffer);

    let write_descriptors = unsafe {
        let pointer = instance
            .get_device_proc_addr(device.handle(), c"vkWriteResourceDescriptorsEXT".as_ptr())
            .ok_or_else(|| "vkWriteResourceDescriptorsEXT is unavailable".to_owned())?;
        std::mem::transmute::<unsafe extern "system" fn(), WriteResourceDescriptors>(pointer)
    };
    let write_samplers = unsafe {
        let pointer = instance
            .get_device_proc_addr(device.handle(), c"vkWriteSamplerDescriptorsEXT".as_ptr())
            .ok_or_else(|| "vkWriteSamplerDescriptorsEXT is unavailable".to_owned())?;
        std::mem::transmute::<unsafe extern "system" fn(), WriteSamplerDescriptors>(pointer)
    };
    let bind_resource_heap = unsafe {
        let pointer = instance
            .get_device_proc_addr(device.handle(), c"vkCmdBindResourceHeapEXT".as_ptr())
            .ok_or_else(|| "vkCmdBindResourceHeapEXT is unavailable".to_owned())?;
        std::mem::transmute::<unsafe extern "system" fn(), CmdBindHeap>(pointer)
    };
    let bind_sampler_heap = unsafe {
        let pointer = instance
            .get_device_proc_addr(device.handle(), c"vkCmdBindSamplerHeapEXT".as_ptr())
            .ok_or_else(|| "vkCmdBindSamplerHeapEXT is unavailable".to_owned())?;
        std::mem::transmute::<unsafe extern "system" fn(), CmdBindHeap>(pointer)
    };
    let push_data = unsafe {
        let pointer = instance
            .get_device_proc_addr(device.handle(), c"vkCmdPushDataEXT".as_ptr())
            .ok_or_else(|| "vkCmdPushDataEXT is unavailable".to_owned())?;
        std::mem::transmute::<unsafe extern "system" fn(), CmdPushData>(pointer)
    };

    let mut host_ranges = Vec::new();
    let device_ranges = [
        DeviceAddressRangeRaw {
            address: target_address,
            size: 16,
        },
        DeviceAddressRangeRaw {
            address: source_address,
            size: 16,
        },
    ];
    let heap_pointer = unsafe {
        device
            .map_memory(heap_memory, 0, plain_heap_size, vk::MemoryMapFlags::empty())
            .map_err(|error| format!("map descriptor heap: {error}"))?
    };
    for index in 0..device_ranges.len() {
        host_ranges.push(HostAddressRangeRaw {
            address: unsafe { heap_pointer.add((buffer_size as usize) * index) }.cast(),
            size: buffer_size as usize,
        });
    }
    let infos: Vec<ResourceDescriptorInfoRaw> = device_ranges
        .iter()
        .map(|range| ResourceDescriptorInfoRaw {
            s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
            p_next: std::ptr::null(),
            descriptor_type: 7,
            data: (range as *const DeviceAddressRangeRaw).cast(),
        })
        .collect();
    let result = unsafe {
        write_descriptors(
            device.handle(),
            infos.len() as u32,
            infos.as_ptr(),
            host_ranges.as_ptr(),
        )
    };
    unsafe { device.unmap_memory(heap_memory) };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkWriteResourceDescriptorsEXT: {result:?}"));
    }

    let mut image_view_usage =
        vk::ImageViewUsageCreateInfo::default().usage(vk::ImageUsageFlags::SAMPLED);
    let mut image_view_min_lod = vk::ImageViewMinLodCreateInfoEXT::default().min_lod(0.0);
    let image_view_info = vk::ImageViewCreateInfo::default()
        .image(input_image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(image_format)
        .subresource_range(subresource);
    let image_view_info = match found.image_view_min_lod {
        true => image_view_info
            .push_next(&mut image_view_min_lod)
            .push_next(&mut image_view_usage),
        false => image_view_info.push_next(&mut image_view_usage),
    };
    let image_descriptor_info = ImageDescriptorInfoRaw {
        s_type: IMAGE_DESCRIPTOR_INFO_EXT,
        p_next: std::ptr::null(),
        view: (&image_view_info as *const vk::ImageViewCreateInfo<'_>).cast(),
        layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL.as_raw(),
    };
    let image_ranges = [
        DeviceAddressRangeRaw {
            address: input_address,
            size: 16,
        },
        DeviceAddressRangeRaw {
            address: image_output_address,
            size: 16,
        },
    ];
    let image_infos = [
        ResourceDescriptorInfoRaw {
            s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
            p_next: std::ptr::null(),
            descriptor_type: vk::DescriptorType::SAMPLED_IMAGE.as_raw(),
            data: (&image_descriptor_info as *const ImageDescriptorInfoRaw).cast(),
        },
        ResourceDescriptorInfoRaw {
            s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
            p_next: std::ptr::null(),
            descriptor_type: vk::DescriptorType::STORAGE_BUFFER.as_raw(),
            data: (&image_ranges[0] as *const DeviceAddressRangeRaw).cast(),
        },
        ResourceDescriptorInfoRaw {
            s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
            p_next: std::ptr::null(),
            descriptor_type: vk::DescriptorType::STORAGE_BUFFER.as_raw(),
            data: (&image_ranges[1] as *const DeviceAddressRangeRaw).cast(),
        },
    ];
    let image_heap_pointer = unsafe {
        device
            .map_memory(
                image_heap_memory,
                0,
                image_heap_size,
                vk::MemoryMapFlags::empty(),
            )
            .map_err(|error| format!("map image descriptor heap: {error}"))?
    };
    let image_host_ranges = [
        HostAddressRangeRaw {
            address: image_heap_pointer.cast(),
            size: image_size as usize,
        },
        HostAddressRangeRaw {
            address: unsafe { image_heap_pointer.add(buffer_offset as usize) }.cast(),
            size: buffer_size as usize,
        },
        HostAddressRangeRaw {
            address: unsafe { image_heap_pointer.add((buffer_offset + buffer_size) as usize) }
                .cast(),
            size: buffer_size as usize,
        },
    ];
    let result = unsafe {
        write_descriptors(
            device.handle(),
            image_infos.len() as u32,
            image_infos.as_ptr(),
            image_host_ranges.as_ptr(),
        )
    };
    unsafe { device.unmap_memory(image_heap_memory) };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkWriteResourceDescriptorsEXT image: {result:?}"));
    }

    let mapping_range = DeviceAddressRangeRaw {
        address: push_output_address,
        size: 16,
    };
    let mapping_info = ResourceDescriptorInfoRaw {
        s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
        p_next: std::ptr::null(),
        descriptor_type: vk::DescriptorType::STORAGE_BUFFER.as_raw(),
        data: (&mapping_range as *const DeviceAddressRangeRaw).cast(),
    };
    let mapping_heap_pointer = unsafe {
        device
            .map_memory(
                mapping_heap_memory,
                0,
                mapping_heap_size,
                vk::MemoryMapFlags::empty(),
            )
            .map_err(|error| format!("map mapping descriptor heap: {error}"))?
    };
    let mapping_host_range = [HostAddressRangeRaw {
        address: mapping_heap_pointer.cast(),
        size: buffer_size as usize,
    }];
    let result = unsafe {
        write_descriptors(
            device.handle(),
            1,
            &mapping_info,
            mapping_host_range.as_ptr(),
        )
    };
    unsafe { device.unmap_memory(mapping_heap_memory) };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkWriteResourceDescriptorsEXT mapping: {result:?}"));
    }

    let sampler_infos = [
        vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::NEAREST)
            .min_filter(vk::Filter::NEAREST)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .max_lod(0.0),
        vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::REPEAT)
            .address_mode_v(vk::SamplerAddressMode::REPEAT)
            .address_mode_w(vk::SamplerAddressMode::REPEAT)
            .max_lod(0.0),
    ];
    let sampler_heap_pointer = unsafe {
        device
            .map_memory(
                sampler_heap_memory,
                0,
                sampler_heap_size,
                vk::MemoryMapFlags::empty(),
            )
            .map_err(|error| format!("map sampler descriptor heap: {error}"))?
    };
    let sampler_host_ranges = [
        HostAddressRangeRaw {
            address: sampler_heap_pointer.cast(),
            size: sampler_size as usize,
        },
        HostAddressRangeRaw {
            address: unsafe { sampler_heap_pointer.add(sampler_size as usize) }.cast(),
            size: sampler_size as usize,
        },
    ];
    let result = unsafe {
        write_samplers(
            device.handle(),
            sampler_infos.len() as u32,
            sampler_infos.as_ptr(),
            sampler_host_ranges.as_ptr(),
        )
    };
    unsafe { device.unmap_memory(sampler_heap_memory) };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkWriteSamplerDescriptorsEXT: {result:?}"));
    }

    if std::env::var_os("LAMPAS_PROBE_UNSUPPORTED").is_some() {
        let (target, target_memory) = allocate_buffer(
            &device,
            &instance,
            found.physical,
            256,
            vk::BufferUsageFlags::TRANSFER_DST,
            host_visible,
        )?;
        let target_pointer = unsafe {
            device
                .map_memory(target_memory, 0, 256, vk::MemoryMapFlags::empty())
                .map_err(|error| format!("map unsupported target: {error}"))?
        };
        let unsupported_info = ResourceDescriptorInfoRaw {
            s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
            p_next: std::ptr::null(),
            descriptor_type: DESCRIPTOR_TYPE_ACCELERATION_STRUCTURE_NV,
            data: std::ptr::null(),
        };
        let unsupported_range = HostAddressRangeRaw {
            address: target_pointer,
            size: buffer_size as usize,
        };
        let result =
            unsafe { write_descriptors(device.handle(), 1, &unsupported_info, &unsupported_range) };
        unsafe { device.unmap_memory(target_memory) };
        let _ = (target, target_memory);
        if result != vk::Result::SUCCESS {
            return Err(format!(
                "unsupported descriptor type write was rejected by the driver: {result:?}"
            ));
        }
    }

    let buffer_shader = untyped_heap_shader();
    let image_shader = untyped_image_shader(buffer_index);
    let push_shader = untyped_pushdata_shader();
    let buffer_pipeline = create_compute_pipeline(&device, &buffer_shader, None)?;
    let image_pipeline = create_compute_pipeline(&device, &image_shader, None)?;
    let mappings = [
        ShaderMappingRaw {
            s_type: DESCRIPTOR_SET_AND_BINDING_MAPPING_EXT,
            p_next: std::ptr::null(),
            descriptor_set: 0,
            first_binding: 0,
            binding_count: 1,
            resource_mask: RESOURCE_TYPE_UNIFORM_BUFFER,
            source: SOURCE_PUSH_DATA,
            source_data: MappingSourceDataRaw {
                push_data_offset: 0,
            },
        },
        ShaderMappingRaw {
            s_type: DESCRIPTOR_SET_AND_BINDING_MAPPING_EXT,
            p_next: std::ptr::null(),
            descriptor_set: 0,
            first_binding: 1,
            binding_count: 1,
            resource_mask: RESOURCE_TYPE_READ_WRITE_STORAGE_BUFFER,
            source: SOURCE_CONSTANT_OFFSET,
            source_data: MappingSourceDataRaw {
                constant_offset: ConstantOffsetRaw {
                    heap_offset: 0,
                    heap_array_stride: 0,
                    embedded_sampler: std::ptr::null(),
                    sampler_heap_offset: 0,
                    sampler_heap_array_stride: 0,
                },
            },
        },
    ];
    let mapping = ShaderMappingInfoRaw {
        s_type: SHADER_MAPPING_INFO_EXT,
        p_next: std::ptr::null(),
        mapping_count: mappings.len() as u32,
        mappings: mappings.as_ptr(),
    };
    let push_pipeline = create_compute_pipeline(&device, &push_shader, Some(&mapping))?;

    let pool_create = vk::CommandPoolCreateInfo::default()
        .queue_family_index(found.queue_family)
        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
    let pool = unsafe { device.create_command_pool(&pool_create, None) }
        .map_err(|error| format!("command pool: {error}"))?;
    let allocate = vk::CommandBufferAllocateInfo::default()
        .command_pool(pool)
        .level(vk::CommandBufferLevel::PRIMARY)
        .command_buffer_count(images.len() as u32);
    let buffers = unsafe { device.allocate_command_buffers(&allocate) }
        .map_err(|error| format!("command buffers: {error}"))?;
    let fence_create = vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
    let fence = unsafe { device.create_fence(&fence_create, None) }
        .map_err(|error| format!("fence: {error}"))?;
    let semaphore_create = vk::SemaphoreCreateInfo::default();
    let acquire_semaphore = unsafe { device.create_semaphore(&semaphore_create, None) }
        .map_err(|error| format!("acquire semaphore: {error}"))?;
    let render_semaphore = unsafe { device.create_semaphore(&semaphore_create, None) }
        .map_err(|error| format!("render semaphore: {error}"))?;
    let bind_info = |address: u64, size: u64, reserved: u64| BindHeapInfoRaw {
        s_type: BIND_HEAP_INFO_EXT,
        p_next: std::ptr::null(),
        heap_range: DeviceAddressRangeRaw { address, size },
        reserved_range_offset: if reserved == 0 { 0 } else { size - reserved },
        reserved_range_size: reserved,
    };
    let plain_bind = bind_info(plain_address, plain_heap_size, resource_reserved);
    let image_bind = bind_info(image_heap_address, image_heap_size, resource_reserved);
    let mapping_bind = bind_info(mapping_heap_address, mapping_heap_size, resource_reserved);
    let sampler_bind = bind_info(sampler_heap_address, sampler_heap_size, sampler_reserved);
    for (index, command_buffer) in buffers.iter().enumerate() {
        let begin = vk::CommandBufferBeginInfo::default();
        let push_value = 77u32.to_le_bytes();
        let push_info = PushDataInfoRaw {
            s_type: PUSH_DATA_INFO_EXT,
            p_next: std::ptr::null(),
            offset: 0,
            data: HostAddressRangeConstRaw {
                address: push_value.as_ptr().cast(),
                size: push_value.len(),
            },
        };
        unsafe {
            device
                .begin_command_buffer(*command_buffer, &begin)
                .map_err(|error| format!("begin command buffer: {error}"))?;
            device.cmd_bind_pipeline(
                *command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                buffer_pipeline,
            );
            bind_resource_heap(*command_buffer, &plain_bind);
            device.cmd_dispatch(*command_buffer, 1, 1, 1);
            device.cmd_bind_pipeline(
                *command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                image_pipeline,
            );
            bind_resource_heap(*command_buffer, &image_bind);
            bind_sampler_heap(*command_buffer, &sampler_bind);
            device.cmd_dispatch(*command_buffer, 1, 1, 1);
            device.cmd_bind_pipeline(
                *command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                push_pipeline,
            );
            bind_resource_heap(*command_buffer, &mapping_bind);
            push_data(*command_buffer, &push_info);
            device.cmd_dispatch(*command_buffer, 1, 1, 1);
        }
        let area = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D {
                width: 64,
                height: 64,
            },
        };
        let clear = vk::ClearValue {
            color: vk::ClearColorValue {
                float32: [64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 1.0],
            },
        };
        let pass_begin = vk::RenderPassBeginInfo::default()
            .render_pass(render_pass)
            .framebuffer(framebuffers[index])
            .render_area(area)
            .clear_values(std::slice::from_ref(&clear));
        unsafe {
            device.cmd_begin_render_pass(*command_buffer, &pass_begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(*command_buffer);
            device
                .end_command_buffer(*command_buffer)
                .map_err(|error| format!("end command buffer: {error}"))?;
        }
    }
    let _ = (
        heap_buffer,
        image_heap_buffer,
        mapping_heap_buffer,
        sampler_heap_buffer,
    );
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(
                swapchain,
                u64::MAX,
                acquire_semaphore,
                vk::Fence::null(),
            )
        }
        .map_err(|error| format!("acquire: {error}"))?;
        unsafe {
            device
                .wait_for_fences(&[fence], true, u64::MAX)
                .map_err(|error| format!("fence wait: {error}"))?;
            device
                .reset_fences(&[fence])
                .map_err(|error| format!("fence reset: {error}"))?;
        }
        let command_buffer = buffers[image_index as usize];
        let waits = [acquire_semaphore];
        let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let command_buffers = [command_buffer];
        let signals = [render_semaphore];
        let submits = [vk::SubmitInfo::default()
            .wait_semaphores(&waits)
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(&command_buffers)
            .signal_semaphores(&signals)];
        unsafe {
            device
                .queue_submit(queue, &submits, fence)
                .map_err(|error| format!("submit: {error}"))?;
        }
        let swapchains = [swapchain];
        let image_indices = [image_index];
        let present = vk::PresentInfoKHR::default()
            .wait_semaphores(&signals)
            .swapchains(&swapchains)
            .image_indices(&image_indices);
        match unsafe { swapchain_device.queue_present(queue, &present) } {
            Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
            Err(error) => return Err(format!("present: {error}")),
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
    }
    let staging = allocate_buffer(
        &device,
        &instance,
        found.physical,
        80,
        vk::BufferUsageFlags::TRANSFER_DST,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let readback_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            None,
        )
    }
    .map_err(|error| format!("readback command pool: {error}"))?;
    let readback = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(readback_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("readback command buffer: {error}"))?
    .remove(0);
    unsafe {
        device
            .begin_command_buffer(
                readback,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin readback: {error}"))?;
        for (slot, buffer) in [
            source_buffer,
            target_buffer,
            input_buffer,
            image_output_buffer,
            push_output_buffer,
        ]
        .into_iter()
        .enumerate()
        {
            device.cmd_copy_buffer(
                readback,
                buffer,
                staging.0,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: slot as u64 * 16,
                    size: 16,
                }],
            );
        }
        device
            .end_command_buffer(readback)
            .map_err(|error| format!("end readback: {error}"))?;
        device
            .queue_submit(
                queue,
                &[vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&readback))],
                vk::Fence::null(),
            )
            .map_err(|error| format!("readback submit: {error}"))?;
        device
            .queue_wait_idle(queue)
            .map_err(|error| format!("readback wait: {error}"))?;
        let pointer = device
            .map_memory(staging.1, 0, 80, vk::MemoryMapFlags::empty())
            .map_err(|error| format!("readback map: {error}"))?;
        let words = std::slice::from_raw_parts(pointer.cast::<u32>(), 20);
        let values = [words[0], words[4], words[8], words[12], words[16]];
        device.unmap_memory(staging.1);
        device.destroy_command_pool(readback_pool, None);
        if values != [42, 42, 41, 296, 78] {
            return Err(format!("descriptor heap output: {values:?}"));
        }
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}
