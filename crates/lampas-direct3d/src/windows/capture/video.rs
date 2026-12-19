use super::*;
use crate::windows::video as video_abi;
use crate::windows::video_encode as encode_abi;
use windows::Win32::Media::MediaFoundation::*;

#[derive(Default)]
struct NativeBuffers {
    pointers: Vec<Vec<*mut c_void>>,
    u32s: Vec<Vec<u32>>,
    blobs: Vec<Vec<u8>>,
}

impl NativeBuffers {
    fn pointer_array(&mut self, values: Vec<*mut c_void>) -> *mut *mut c_void {
        if values.is_empty() {
            return std::ptr::null_mut();
        }
        self.pointers.push(values);
        self.pointers
            .last_mut()
            .expect("pointer array was just pushed")
            .as_mut_ptr()
    }

    fn u32_array(&mut self, values: Vec<u32>) -> *mut u32 {
        if values.is_empty() {
            return std::ptr::null_mut();
        }
        self.u32s.push(values);
        self.u32s
            .last_mut()
            .expect("u32 array was just pushed")
            .as_mut_ptr()
    }

    fn blob(&mut self, data: Vec<u8>) -> (*mut c_void, u32) {
        if data.is_empty() {
            return (std::ptr::null_mut(), 0);
        }
        let len = data.len() as u32;
        self.blobs.push(data);
        (
            self.blobs
                .last_mut()
                .expect("blob was just pushed")
                .as_mut_ptr()
                .cast(),
            len,
        )
    }
}

unsafe fn video_slot<F>(raw: *mut c_void, slot: usize) -> F {
    let value = unsafe { video_abi::slot_function(raw, slot) };
    unsafe { std::mem::transmute_copy::<usize, F>(&value) }
}

unsafe fn resolve_optional_resource_pair(raw: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if raw.is_null() {
        (None, std::ptr::null_mut())
    } else {
        let (id, inner) = unsafe { resolve_resource(raw) };
        ((!id.is_none()).then_some(id), inner)
    }
}

fn resource_manually(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12Resource>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12Resource::from_raw(raw) })
    })
}

fn decoder_heap_manually(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12VideoDecoderHeap>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12VideoDecoderHeap::from_raw(raw) })
    })
}

fn motion_vector_heap_manually(
    raw: *mut c_void,
) -> ManuallyDrop<Option<ID3D12VideoMotionVectorHeap>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12VideoMotionVectorHeap::from_raw(raw) })
    })
}

unsafe fn resolve_kind(
    pointer: *mut c_void,
    kind: Kind,
    description: &str,
) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture(&format!("Direct3D 12 {description} received a null object"));
    }
    let resolution = lookup_resolution(pointer, kind, description);
    (resolution.id(), resolution.inner())
}

unsafe fn resolve_optional_kind(
    pointer: *mut c_void,
    kind: Kind,
    description: &str,
) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        (None, std::ptr::null_mut())
    } else {
        let (id, inner) = unsafe { resolve_kind(pointer, kind, description) };
        ((!id.is_none()).then_some(id), inner)
    }
}

unsafe fn record_video_object(model: md::VideoObject) -> u32 {
    let mut guard = state();
    if guard.finished {
        return 0;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::Video {
        id: ObjectId::from_raw(id),
        object: model,
    });
    id
}

fn tracked_resource_id(pointer: *mut c_void) -> Result<Option<ObjectId>, String> {
    if pointer.is_null() {
        return Ok(None);
    }
    let reference = ResourceRef::resolve(pointer, "video encoder");
    if reference.foreign() {
        foreign_mark();
        return Ok(None);
    }
    Ok(reference.optional_id())
}

fn inner_pointer_for_model(id: Option<ObjectId>) -> Result<*mut c_void, String> {
    let Some(id) = id else {
        return Ok(std::ptr::null_mut());
    };
    let registry = wrapper_registry();
    for entry in registry.values() {
        if entry.2 == id.raw() && entry.1 == Kind::Resource && entry.2 != 0 {
            return Ok(entry.0 as *mut c_void);
        }
    }
    for entry in registry.values() {
        if entry.2 == id.raw() && entry.2 != 0 {
            return Ok(entry.0 as *mut c_void);
        }
    }
    Err(format!(
        "Direct3D 12 video encoder object {} is no longer available",
        id.raw()
    ))
}

fn inner_pointer_for_fence(id: Option<ObjectId>) -> Result<*mut c_void, String> {
    let Some(id) = id else {
        return Ok(std::ptr::null_mut());
    };
    let registry = wrapper_registry();
    for entry in registry.values() {
        if entry.2 == id.raw() && entry.1 == Kind::Fence && entry.2 != 0 {
            return Ok(entry.0 as *mut c_void);
        }
    }
    Err(format!(
        "Direct3D 12 video encoder fence {} is no longer available",
        id.raw()
    ))
}

fn record_video_host_submission(submission: md::Submission) {
    let mut guard = state();
    if guard.finished {
        return;
    }
    let Some(frame) = guard.active.as_ref().map(|active| active.frame) else {
        abort_capture(
            "Direct3D 12 video host operation ran outside an active captured frame, which lampas cannot record",
        );
    };
    let writes: Vec<u32> = match &submission {
        md::Submission::VideoDeviceExecuteExtensionCommand {
            parameters, output, ..
        } => parameters
            .references
            .iter()
            .chain(output.references.iter())
            .map(|reference| reference.resource.raw())
            .filter(|resource| *resource != 0)
            .collect(),
        _ => Vec::new(),
    };
    if let Some(active) = guard.active.as_mut() {
        active.writes.extend(writes);
    }
    guard
        .records
        .push(md::Record::Submission { frame, submission });
}

fn prepare_extension_parameters(
    data: *const c_void,
    size: usize,
    description: &str,
) -> Result<(Vec<u8>, md::VideoParameterPayload), String> {
    if size > md::MAX_VIDEO_PARAMETER_BYTES {
        return Err(format!(
            "Direct3D 12 {description} has {size} parameter bytes, exceeding the {} byte limit",
            md::MAX_VIDEO_PARAMETER_BYTES
        ));
    }
    if size == 0 {
        let payload = md::VideoParameterPayload::new(Vec::new(), Vec::new())
            .map_err(|error| error.to_string())?;
        return Ok((Vec::new(), payload));
    }
    if data.is_null() {
        return Err(format!(
            "Direct3D 12 {description} received {size} parameter bytes with a null pointer"
        ));
    }
    let original = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec();
    let mut forwarded = original.clone();
    let mut references = Vec::new();
    let registry = wrapper_registry();
    let mut offset = 0usize;
    while offset + 8 <= original.len() {
        let value = u64::from_ne_bytes(
            original[offset..offset + 8]
                .try_into()
                .expect("eight bytes"),
        );
        if let Some((inner, kind, object_id)) = registry.get(&(value as usize))
            && *kind == Kind::Resource
            && *object_id != 0
        {
            references.push(md::VideoParameterReference {
                offset: offset as u32,
                resource: ObjectId::from_raw(*object_id),
            });
            forwarded[offset..offset + 8].copy_from_slice(&(*inner as u64).to_ne_bytes());
            offset += 8;
        } else {
            offset += 1;
        }
    }
    let model =
        md::VideoParameterPayload::new(original, references).map_err(|error| error.to_string())?;
    Ok((forwarded, model))
}

fn capture_extension_output(
    data: *const c_void,
    size: usize,
    description: &str,
) -> Result<md::VideoParameterPayload, String> {
    if size > md::MAX_VIDEO_PARAMETER_BYTES {
        return Err(format!(
            "Direct3D 12 {description} has {size} output bytes, exceeding the {} byte limit",
            md::MAX_VIDEO_PARAMETER_BYTES
        ));
    }
    if size == 0 {
        return md::VideoParameterPayload::new(Vec::new(), Vec::new())
            .map_err(|error| error.to_string());
    }
    if data.is_null() {
        return Err(format!(
            "Direct3D 12 {description} received {size} output bytes with a null pointer"
        ));
    }
    let original = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec();
    let mut canonical = original.clone();
    let mut references = Vec::new();
    let registry = wrapper_registry();
    let mut reverse = BTreeMap::new();
    for (pointer, entry) in registry.iter() {
        if entry.1 == Kind::Resource && entry.2 != 0 {
            reverse.entry(entry.0).or_insert((*pointer, entry.2));
        }
    }
    let mut offset = 0usize;
    while offset + 8 <= original.len() {
        let value = u64::from_ne_bytes(
            original[offset..offset + 8]
                .try_into()
                .expect("eight bytes"),
        );
        if let Some((wrapper_pointer, object_id)) = reverse.get(&(value as usize)) {
            references.push(md::VideoParameterReference {
                offset: offset as u32,
                resource: ObjectId::from_raw(*object_id),
            });
            canonical[offset..offset + 8].copy_from_slice(&(*wrapper_pointer as u64).to_ne_bytes());
            offset += 8;
        } else {
            offset += 1;
        }
    }
    md::VideoParameterPayload::new(canonical, references).map_err(|error| error.to_string())
}

fn video_object_table(kind: Kind) -> Vec<usize> {
    let slots = match kind {
        Kind::VideoDecoder => std::mem::size_of::<ID3D12VideoDecoder1_Vtbl>() / 8,
        Kind::VideoDecoderHeap => std::mem::size_of::<ID3D12VideoDecoderHeap1_Vtbl>() / 8,
        Kind::VideoProcessor => std::mem::size_of::<ID3D12VideoProcessor1_Vtbl>() / 8 + 1,
        Kind::VideoMotionEstimator => std::mem::size_of::<ID3D12VideoMotionEstimator_Vtbl>() / 8,
        Kind::VideoMotionVectorHeap => std::mem::size_of::<ID3D12VideoMotionVectorHeap_Vtbl>() / 8,
        Kind::VideoEncoder => encode_abi::VIDEO_ENCODER_VTABLE_SLOTS + 1,
        Kind::VideoEncoderHeap => std::mem::size_of::<ID3D12VideoEncoderHeap_Vtbl>() / 8 + 1,
        Kind::VideoExtensionCommand => std::mem::size_of::<ID3D12VideoExtensionCommand_Vtbl>() / 8,
        _ => abort_capture("Direct3D 12 video object table requested for an unsupported kind"),
    };
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    if kind == Kind::VideoEncoder {
        table[encode_abi::VIDEO_ENCODER1_RESOLVE_CPU] =
            proxy_encoder_cpu_resolve as *const () as usize;
    }
    table
}

unsafe fn finish_video_object(
    raw: *mut c_void,
    kind: Kind,
    model: md::VideoObject,
    output: *mut *mut c_void,
) {
    let id = unsafe { record_video_object(model) };
    let table = video_object_table(kind);
    let wrapped = unsafe { wrap_object(raw, kind, id, table) };
    unsafe { *output = wrapped };
}

pub(super) fn video_device_table() -> Vec<usize> {
    let mut table =
        vec![proxy_video_device_unsupported as *const () as usize; video_abi::VIDEO_DEVICE5_SLOTS];
    table[0] = super::proxy_query_interface as *const () as usize;
    table[1] = super::proxy_add_ref as *const () as usize;
    table[2] = super::proxy_release as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CheckFeatureSupport) / 8] =
        proxy_video_check_feature_support as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CreateVideoDecoder) / 8] =
        proxy_create_video_decoder as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CreateVideoDecoderHeap) / 8] =
        proxy_create_video_decoder_heap as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CreateVideoProcessor) / 8] =
        proxy_create_video_processor as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice1_Vtbl, CreateVideoMotionEstimator) / 8] =
        proxy_create_video_motion_estimator as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice1_Vtbl, CreateVideoMotionVectorHeap) / 8] =
        proxy_create_video_motion_vector_heap as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoDecoder1) / 8] =
        proxy_create_video_decoder1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoDecoderHeap1) / 8] =
        proxy_create_video_decoder_heap1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoProcessor1) / 8] =
        proxy_create_video_processor1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoExtensionCommand) / 8] =
        proxy_create_video_extension_command as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, ExecuteExtensionCommand) / 8] =
        proxy_execute_video_extension_command as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice3_Vtbl, CreateVideoEncoder) / 8] =
        proxy_create_video_encoder as *const () as usize;
    table[std::mem::offset_of!(ID3D12VideoDevice3_Vtbl, CreateVideoEncoderHeap) / 8] =
        proxy_create_video_encoder_heap as *const () as usize;
    table[video_abi::VIDEO_DEVICE4_CREATE_ENCODER_HEAP1] =
        proxy_create_video_encoder_heap1 as *const () as usize;
    table[video_abi::VIDEO_DEVICE5_CREATE_PROCESSOR2] =
        proxy_create_video_processor2 as *const () as usize;
    table
}

unsafe extern "system" fn proxy_video_device_unsupported(_this: *mut c_void) {
    abort_capture("the captured program called an unsupported Direct3D 12 video device method");
}

unsafe extern "system" fn proxy_video_check_feature_support(
    this: *mut c_void,
    feature: D3D12_FEATURE_VIDEO,
    data: *mut c_void,
    size: u32,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        D3D12_FEATURE_VIDEO,
        *mut c_void,
        u32,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CheckFeatureSupport) / 8,
        )
    };
    unsafe { call(proxy.native, feature, data, size) }
}

unsafe extern "system" fn proxy_create_video_decoder(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_DECODER_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_DECODER_DESC,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CreateVideoDecoder) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoDecoder received a null descriptor");
    }
    let model = md::VideoObject::Decoder {
        desc: video_abi::decoder_desc_from_windows(unsafe { &*desc }),
        protected_session: None,
    };
    unsafe { finish_video_object(raw, Kind::VideoDecoder, model, output) };
    result
}

unsafe extern "system" fn proxy_create_video_decoder1(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_DECODER_DESC,
    session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (session_id, session_inner) = unsafe { resolve_protected_session(session) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_DECODER_DESC,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoDecoder1) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, session_inner, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoDecoder1 received a null descriptor");
    }
    let model = md::VideoObject::Decoder {
        desc: video_abi::decoder_desc_from_windows(unsafe { &*desc }),
        protected_session: session_id,
    };
    unsafe { finish_video_object(raw, Kind::VideoDecoder, model, output) };
    result
}

unsafe extern "system" fn proxy_create_video_decoder_heap(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_DECODER_HEAP_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_DECODER_HEAP_DESC,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CreateVideoDecoderHeap) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoDecoderHeap received a null descriptor");
    }
    let model = md::VideoObject::DecoderHeap {
        desc: video_abi::decoder_heap_desc_from_windows(unsafe { &*desc }),
        protected_session: None,
    };
    unsafe { finish_video_object(raw, Kind::VideoDecoderHeap, model, output) };
    result
}

unsafe extern "system" fn proxy_create_video_decoder_heap1(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_DECODER_HEAP_DESC,
    session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (session_id, session_inner) = unsafe { resolve_protected_session(session) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_DECODER_HEAP_DESC,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoDecoderHeap1) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, session_inner, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoDecoderHeap1 received a null descriptor");
    }
    let model = md::VideoObject::DecoderHeap {
        desc: video_abi::decoder_heap_desc_from_windows(unsafe { &*desc }),
        protected_session: session_id,
    };
    unsafe { finish_video_object(raw, Kind::VideoDecoderHeap, model, output) };
    result
}

unsafe fn parse_input_descs<T>(
    count: u32,
    descs: *const T,
    description: &str,
    convert: impl Fn(&T) -> md::VideoProcessInputStreamDesc,
) -> Vec<md::VideoProcessInputStreamDesc> {
    if count == 0 {
        return Vec::new();
    }
    if descs.is_null() {
        abort_capture(&format!(
            "Direct3D 12 {description} received {count} input stream descriptors with a null pointer"
        ));
    }
    unsafe { std::slice::from_raw_parts(descs, count as usize) }
        .iter()
        .map(convert)
        .collect()
}

unsafe fn parse_output_desc(
    desc: *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
    description: &str,
) -> md::VideoProcessOutputStreamDesc {
    if desc.is_null() {
        abort_capture(&format!(
            "Direct3D 12 {description} received a null output descriptor"
        ));
    }
    video_abi::process_output_desc_from_windows(unsafe { &*desc })
}

unsafe extern "system" fn proxy_create_video_processor(
    this: *mut c_void,
    node_mask: u32,
    output: *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
    input_count: u32,
    inputs: *const D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
    riid: *const GUID,
    output_ptr: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
        u32,
        *const D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CreateVideoProcessor) / 8,
        )
    };
    let result = unsafe {
        call(
            proxy.native,
            node_mask,
            output,
            input_count,
            inputs,
            riid,
            output_ptr,
        )
    };
    if result.0 < 0 || output_ptr.is_null() {
        return result;
    }
    let raw = unsafe { *output_ptr };
    if raw.is_null() {
        return result;
    }
    let model = md::VideoObject::Processor {
        node_mask,
        protected_session: None,
        output: unsafe { parse_output_desc(output, "CreateVideoProcessor") },
        inputs: unsafe {
            parse_input_descs(input_count, inputs, "CreateVideoProcessor", |desc| {
                video_abi::process_input_desc_from_windows(desc)
            })
        },
        lut: false,
    };
    unsafe { finish_video_object(raw, Kind::VideoProcessor, model, output_ptr) };
    result
}

unsafe extern "system" fn proxy_create_video_processor1(
    this: *mut c_void,
    node_mask: u32,
    output: *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
    input_count: u32,
    inputs: *const D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
    session: *mut c_void,
    riid: *const GUID,
    output_ptr: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (session_id, session_inner) = unsafe { resolve_protected_session(session) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
        u32,
        *const D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoProcessor1) / 8,
        )
    };
    let result = unsafe {
        call(
            proxy.native,
            node_mask,
            output,
            input_count,
            inputs,
            session_inner,
            riid,
            output_ptr,
        )
    };
    if result.0 < 0 || output_ptr.is_null() {
        return result;
    }
    let raw = unsafe { *output_ptr };
    if raw.is_null() {
        return result;
    }
    let model = md::VideoObject::Processor {
        node_mask,
        protected_session: session_id,
        output: unsafe { parse_output_desc(output, "CreateVideoProcessor1") },
        inputs: unsafe {
            parse_input_descs(input_count, inputs, "CreateVideoProcessor1", |desc| {
                video_abi::process_input_desc_from_windows(desc)
            })
        },
        lut: false,
    };
    unsafe { finish_video_object(raw, Kind::VideoProcessor, model, output_ptr) };
    result
}

unsafe extern "system" fn proxy_create_video_processor2(
    this: *mut c_void,
    node_mask: u32,
    output: *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
    input_count: u32,
    inputs: *const video_abi::ProcessInputStreamDesc1,
    session: *mut c_void,
    riid: *const GUID,
    output_ptr: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (session_id, session_inner) = unsafe { resolve_protected_session(session) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
        u32,
        *const video_abi::ProcessInputStreamDesc1,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { video_slot(proxy.native, video_abi::VIDEO_DEVICE5_CREATE_PROCESSOR2) };
    let result = unsafe {
        call(
            proxy.native,
            node_mask,
            output,
            input_count,
            inputs,
            session_inner,
            riid,
            output_ptr,
        )
    };
    if result.0 < 0 || output_ptr.is_null() {
        return result;
    }
    let raw = unsafe { *output_ptr };
    if raw.is_null() {
        return result;
    }
    let model = md::VideoObject::Processor {
        node_mask,
        protected_session: session_id,
        output: unsafe { parse_output_desc(output, "CreateVideoProcessor2") },
        inputs: unsafe {
            parse_input_descs(input_count, inputs, "CreateVideoProcessor2", |desc| {
                video_abi::process_input_desc1_from_windows(desc)
            })
        },
        lut: true,
    };
    unsafe { finish_video_object(raw, Kind::VideoProcessor, model, output_ptr) };
    result
}

unsafe extern "system" fn proxy_create_video_motion_estimator(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_MOTION_ESTIMATOR_DESC,
    session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (session_id, session_inner) = unsafe { resolve_protected_session(session) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_MOTION_ESTIMATOR_DESC,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice1_Vtbl, CreateVideoMotionEstimator) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, session_inner, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoMotionEstimator received a null descriptor");
    }
    let model = md::VideoObject::MotionEstimator {
        desc: video_abi::motion_estimator_desc_from_windows(unsafe { &*desc }),
        protected_session: session_id,
    };
    unsafe { finish_video_object(raw, Kind::VideoMotionEstimator, model, output) };
    result
}

unsafe extern "system" fn proxy_create_video_motion_vector_heap(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_MOTION_VECTOR_HEAP_DESC,
    session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (session_id, session_inner) = unsafe { resolve_protected_session(session) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_MOTION_VECTOR_HEAP_DESC,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice1_Vtbl, CreateVideoMotionVectorHeap) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, session_inner, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoMotionVectorHeap received a null descriptor");
    }
    let model = md::VideoObject::MotionVectorHeap {
        desc: md::VideoMotionEstimatorDesc {
            node_mask: unsafe { desc.as_ref() }.expect("checked non-null").NodeMask,
            input_format: unsafe { desc.as_ref() }
                .expect("checked non-null")
                .InputFormat
                .0 as u32,
            block_size: unsafe { desc.as_ref() }
                .expect("checked non-null")
                .BlockSize
                .0,
            precision: unsafe { desc.as_ref() }
                .expect("checked non-null")
                .Precision
                .0,
            size_range: video_abi::size_range_from_windows(
                unsafe { desc.as_ref() }
                    .expect("checked non-null")
                    .SizeRange,
            ),
        },
        protected_session: session_id,
    };
    unsafe { finish_video_object(raw, Kind::VideoMotionVectorHeap, model, output) };
    result
}

unsafe extern "system" fn proxy_create_video_extension_command(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_EXTENSION_COMMAND_DESC,
    creation: *const c_void,
    creation_size: usize,
    session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (session_id, session_inner) = unsafe { resolve_protected_session(session) };
    let (forwarded, parameters) = match prepare_extension_parameters(
        creation,
        creation_size,
        "CreateVideoExtensionCommand",
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_EXTENSION_COMMAND_DESC,
        *const c_void,
        usize,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoExtensionCommand) / 8,
        )
    };
    let result = unsafe {
        call(
            proxy.native,
            desc,
            if forwarded.is_empty() {
                std::ptr::null()
            } else {
                forwarded.as_ptr().cast()
            },
            forwarded.len(),
            session_inner,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoExtensionCommand received a null descriptor");
    }
    let model = md::VideoObject::ExtensionCommand {
        desc: encode_abi::extension_desc_from_windows(unsafe { &*desc }),
        parameters,
        protected_session: session_id,
    };
    unsafe { finish_video_object(raw, Kind::VideoExtensionCommand, model, output) };
    result
}

unsafe extern "system" fn proxy_execute_video_extension_command(
    this: *mut c_void,
    command: *mut c_void,
    parameters: *const c_void,
    parameters_size: usize,
    output: *mut c_void,
    output_size: usize,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let (command_id, command_inner) = unsafe {
        resolve_kind(
            command,
            Kind::VideoExtensionCommand,
            "ExecuteExtensionCommand command",
        )
    };
    let (forwarded, model) = match prepare_extension_parameters(
        parameters,
        parameters_size,
        "ExecuteExtensionCommand",
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const c_void,
        usize,
        *mut c_void,
        usize,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, ExecuteExtensionCommand) / 8,
        )
    };
    let result = unsafe {
        call(
            proxy.native,
            command_inner,
            if forwarded.is_empty() {
                std::ptr::null()
            } else {
                forwarded.as_ptr().cast()
            },
            forwarded.len(),
            output,
            output_size,
        )
    };
    if result.0 >= 0 && !state().finished {
        let output_payload =
            match capture_extension_output(output, output_size, "ExecuteExtensionCommand") {
                Ok(value) => value,
                Err(message) => abort_capture(&message),
            };
        record_video_host_submission(md::Submission::VideoDeviceExecuteExtensionCommand {
            extension_command: command_id,
            parameters: model,
            output: output_payload,
        });
    }
    result
}

unsafe extern "system" fn proxy_create_video_encoder(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_ENCODER_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_ENCODER_DESC,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice3_Vtbl, CreateVideoEncoder) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoEncoder received a null descriptor");
    }
    let model_desc = match encode_abi::encoder_desc_from_windows(unsafe { &*desc }) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model = md::VideoObject::Encoder {
        desc: model_desc,
        protected_session: None,
    };
    unsafe { finish_video_object(raw, Kind::VideoEncoder, model, output) };
    result
}

unsafe extern "system" fn proxy_create_video_encoder_heap(
    this: *mut c_void,
    desc: *const D3D12_VIDEO_ENCODER_HEAP_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_ENCODER_HEAP_DESC,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe {
        video_slot(
            proxy.native,
            std::mem::offset_of!(ID3D12VideoDevice3_Vtbl, CreateVideoEncoderHeap) / 8,
        )
    };
    let result = unsafe { call(proxy.native, desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoEncoderHeap received a null descriptor");
    }
    let model_desc = match encode_abi::encoder_heap_desc_from_windows(unsafe { &*desc }) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model = md::VideoObject::EncoderHeap {
        desc: model_desc,
        protected_session: None,
    };
    unsafe { finish_video_object(raw, Kind::VideoEncoderHeap, model, output) };
    result
}

unsafe extern "system" fn proxy_create_video_encoder_heap1(
    this: *mut c_void,
    desc: *const c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT =
        unsafe { video_slot(proxy.native, video_abi::VIDEO_DEVICE4_CREATE_ENCODER_HEAP1) };
    let result = unsafe { call(proxy.native, desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateVideoEncoderHeap1 received a null descriptor");
    }
    let model_desc = match encode_abi::encoder_heap_desc1_from_windows(unsafe {
        &*desc.cast::<encode_abi::EncoderHeapDesc1>()
    }) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model = md::VideoObject::EncoderHeap {
        desc: model_desc,
        protected_session: None,
    };
    unsafe { finish_video_object(raw, Kind::VideoEncoderHeap, model, output) };
    result
}

pub(super) fn command_list_table(kind: Kind) -> Vec<usize> {
    let slots = match kind {
        Kind::VideoDecodeCommandList => video_abi::VIDEO_DECODE_LIST4_SLOTS,
        Kind::VideoProcessCommandList => video_abi::VIDEO_PROCESS_LIST5_SLOTS,
        Kind::VideoEncodeCommandList => video_abi::VIDEO_ENCODE_LIST5_SLOTS,
        _ => {
            abort_capture("Direct3D 12 video command list table requested for an unsupported kind")
        }
    };
    let mut table = vec![video_list_unsupported as *const () as usize; slots];
    set_common(&mut table);
    forward_base(&mut table, video_abi::VIDEO_LIST_COMMON - 1);
    table[video_abi::VIDEO_LIST_CLOSE] = forwarder(video_abi::VIDEO_LIST_CLOSE);
    table[video_abi::VIDEO_LIST_RESET] = video_list_reset as *const () as usize;
    table[video_abi::VIDEO_LIST_CLEAR_STATE] = video_list_clear_state as *const () as usize;
    table[video_abi::VIDEO_LIST_RESOURCE_BARRIER] =
        video_list_resource_barrier as *const () as usize;
    table[video_abi::VIDEO_LIST_DISCARD_RESOURCE] =
        video_list_discard_resource as *const () as usize;
    table[video_abi::VIDEO_LIST_BEGIN_QUERY] = video_list_begin_query as *const () as usize;
    table[video_abi::VIDEO_LIST_END_QUERY] = video_list_end_query as *const () as usize;
    table[video_abi::VIDEO_LIST_RESOLVE_QUERY_DATA] =
        video_list_resolve_query_data as *const () as usize;
    table[video_abi::VIDEO_LIST_SET_PREDICATION] = video_list_set_predication as *const () as usize;
    table[video_abi::VIDEO_LIST_SET_MARKER] = video_list_set_marker as *const () as usize;
    table[video_abi::VIDEO_LIST_BEGIN_EVENT] = video_list_begin_event as *const () as usize;
    table[video_abi::VIDEO_LIST_END_EVENT] = video_list_end_event as *const () as usize;
    table[video_abi::VIDEO_LIST_BARRIER] = video_list_barrier as *const () as usize;
    match kind {
        Kind::VideoDecodeCommandList => {
            table[video_abi::VIDEO_DECODE_FRAME] = video_decode_frame as *const () as usize;
            table[video_abi::VIDEO_DECODE_FRAME1] = video_decode_frame1 as *const () as usize;
            table[video_abi::VIDEO_LIST_WRITE_BUFFER_IMMEDIATE] =
                video_list_write_buffer_immediate as *const () as usize;
            table[video_abi::VIDEO_LIST_SET_SESSION] = video_list_set_session as *const () as usize;
            table[video_abi::VIDEO_LIST_INITIALIZE_EXTENSION] =
                video_list_initialize_extension as *const () as usize;
            table[video_abi::VIDEO_LIST_EXECUTE_EXTENSION] =
                video_list_execute_extension as *const () as usize;
            table[video_abi::VIDEO_DECODE_WAIT_BARRIER] =
                video_list_wait_barrier as *const () as usize;
            table[video_abi::VIDEO_DECODE_SIGNAL_BARRIER] =
                video_list_signal_barrier as *const () as usize;
        }
        Kind::VideoProcessCommandList => {
            table[video_abi::VIDEO_PROCESS_FRAMES] = video_process_frames as *const () as usize;
            table[video_abi::VIDEO_PROCESS_FRAMES1] = video_process_frames1 as *const () as usize;
            table[video_abi::VIDEO_PROCESS_FRAMES2] = video_process_frames2 as *const () as usize;
            table[video_abi::VIDEO_LIST_WRITE_BUFFER_IMMEDIATE] =
                video_list_write_buffer_immediate as *const () as usize;
            table[video_abi::VIDEO_LIST_SET_SESSION] = video_list_set_session as *const () as usize;
            table[video_abi::VIDEO_LIST_INITIALIZE_EXTENSION] =
                video_list_initialize_extension as *const () as usize;
            table[video_abi::VIDEO_LIST_EXECUTE_EXTENSION] =
                video_list_execute_extension as *const () as usize;
            table[video_abi::VIDEO_PROCESS_WAIT_BARRIER] =
                video_list_wait_barrier as *const () as usize;
            table[video_abi::VIDEO_PROCESS_SIGNAL_BARRIER] =
                video_list_signal_barrier as *const () as usize;
        }
        Kind::VideoEncodeCommandList => {
            table[video_abi::VIDEO_ENCODE_ESTIMATE_MOTION] =
                video_encode_estimate_motion as *const () as usize;
            table[video_abi::VIDEO_ENCODE_RESOLVE_MOTION_VECTOR_HEAP] =
                video_encode_resolve_motion_vector_heap as *const () as usize;
            table[video_abi::VIDEO_ENCODE_WRITE_BUFFER_IMMEDIATE] =
                video_list_write_buffer_immediate as *const () as usize;
            table[video_abi::VIDEO_ENCODE_SET_SESSION] =
                video_list_set_session as *const () as usize;
            table[video_abi::VIDEO_ENCODE_INITIALIZE_EXTENSION] =
                video_list_initialize_extension as *const () as usize;
            table[video_abi::VIDEO_ENCODE_EXECUTE_EXTENSION] =
                video_list_execute_extension as *const () as usize;
            table[video_abi::VIDEO_ENCODE_FRAME] = video_list_encode_frame as *const () as usize;
            table[video_abi::VIDEO_ENCODE_RESOLVE_METADATA] =
                video_list_resolve_metadata as *const () as usize;
            table[video_abi::VIDEO_ENCODE_BARRIER] = video_list_barrier as *const () as usize;
            table[video_abi::VIDEO_ENCODE_LIST3_SLOTS] =
                video_list_encode_frame1 as *const () as usize;
            table[video_abi::VIDEO_ENCODE_LIST3_SLOTS + 1] =
                video_list_resolve_metadata1 as *const () as usize;
            table[video_abi::VIDEO_ENCODE_LIST3_SLOTS + 2] =
                video_list_resolve_input_layout as *const () as usize;
            table[video_abi::VIDEO_ENCODE_WAIT_BARRIER] =
                video_list_wait_barrier as *const () as usize;
            table[video_abi::VIDEO_ENCODE_SIGNAL_BARRIER] =
                video_list_signal_barrier as *const () as usize;
        }
        _ => unreachable!(),
    }
    table
}

unsafe extern "system" fn video_list_unsupported(_this: *mut c_void) {
    abort_capture(
        "the captured program called an unsupported Direct3D 12 video command list method",
    );
}

unsafe fn call_list_slot_generic(wrapper: &Wrapper, slot: usize, args: [usize; 6]) -> usize {
    let call: unsafe extern "system" fn(
        *mut c_void,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> usize = unsafe { video_slot(wrapper.inner, slot) };
    unsafe {
        call(
            wrapper.inner,
            args[0],
            args[1],
            args[2],
            args[3],
            args[4],
            args[5],
        )
    }
}

unsafe fn extension_command_slot(kind: Kind, initialize: bool) -> usize {
    match (kind, initialize) {
        (Kind::VideoEncodeCommandList, true) => video_abi::VIDEO_ENCODE_INITIALIZE_EXTENSION,
        (Kind::VideoEncodeCommandList, false) => video_abi::VIDEO_ENCODE_EXECUTE_EXTENSION,
        (_, true) => video_abi::VIDEO_LIST_INITIALIZE_EXTENSION,
        (_, false) => video_abi::VIDEO_LIST_EXECUTE_EXTENSION,
    }
}

unsafe extern "system" fn video_list_initialize_extension(
    this: *mut c_void,
    command: *mut c_void,
    parameters: *const c_void,
    parameters_size: usize,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (command_id, command_inner) = unsafe {
        resolve_kind(
            command,
            Kind::VideoExtensionCommand,
            "InitializeExtensionCommand command",
        )
    };
    let (forwarded, model) = match prepare_extension_parameters(
        parameters,
        parameters_size,
        "InitializeExtensionCommand",
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let slot = unsafe { extension_command_slot(wrapper.kind, true) };
    unsafe {
        call_list_slot_generic(
            wrapper,
            slot,
            [
                command_inner as usize,
                if forwarded.is_empty() {
                    std::ptr::null::<c_void>() as usize
                } else {
                    forwarded.as_ptr() as usize
                },
                forwarded.len(),
                0,
                0,
                0,
            ],
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::VideoInitializeExtensionCommand {
            extension_command: command_id,
            parameters: model,
        })
    });
}

unsafe extern "system" fn video_list_execute_extension(
    this: *mut c_void,
    command: *mut c_void,
    parameters: *const c_void,
    parameters_size: usize,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (command_id, command_inner) = unsafe {
        resolve_kind(
            command,
            Kind::VideoExtensionCommand,
            "ExecuteExtensionCommand command",
        )
    };
    let (forwarded, model) = match prepare_extension_parameters(
        parameters,
        parameters_size,
        "ExecuteExtensionCommand",
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let slot = unsafe { extension_command_slot(wrapper.kind, false) };
    unsafe {
        call_list_slot_generic(
            wrapper,
            slot,
            [
                command_inner as usize,
                if forwarded.is_empty() {
                    std::ptr::null::<c_void>() as usize
                } else {
                    forwarded.as_ptr() as usize
                },
                forwarded.len(),
                0,
                0,
                0,
            ],
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::VideoExecuteExtensionCommand {
            extension_command: command_id,
            parameters: model,
        })
    });
}

fn native_encoder_codec(encoder_inner: *mut c_void) -> i32 {
    let call: unsafe extern "system" fn(*mut c_void) -> D3D12_VIDEO_ENCODER_CODEC = unsafe {
        video_slot(
            encoder_inner,
            std::mem::offset_of!(ID3D12VideoEncoder_Vtbl, GetCodec) / 8,
        )
    };
    unsafe { call(encoder_inner) }.0
}

unsafe extern "system" fn video_list_encode_frame(
    this: *mut c_void,
    encoder: *mut c_void,
    heap: *mut c_void,
    input: *const D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS,
    output: *const D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if input.is_null() || output.is_null() {
        abort_capture("Direct3D 12 EncodeFrame received a null argument structure");
    }
    let (encoder_id, encoder_inner) =
        unsafe { resolve_kind(encoder, Kind::VideoEncoder, "EncodeFrame encoder") };
    let (heap_id, heap_inner) =
        unsafe { resolve_kind(heap, Kind::VideoEncoderHeap, "EncodeFrame heap") };
    let codec = native_encoder_codec(encoder_inner);
    let model_input = match encode_abi::encode_input_from_windows(
        unsafe { &*input },
        codec,
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_output =
        match encode_abi::encode_output_from_windows(unsafe { &*output }, &tracked_resource_id) {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let mut arena = encode_abi::NativeArena::default();
    let native_input = match encode_abi::encode_input_to_windows(
        &model_input,
        &inner_pointer_for_model,
        &mut arena,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let native_output =
        match encode_abi::encode_output_to_windows(&model_output, &inner_pointer_for_model) {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS,
        *const D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_ENCODE_FRAME) };
    unsafe {
        call(
            wrapper.inner,
            encoder_inner,
            heap_inner,
            &native_input,
            &native_output,
        )
    };
    drop(arena);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoEncodeFrame {
            encoder: encoder_id,
            heap: heap_id,
            output: model_output,
            input: model_input,
        })
    });
}

unsafe extern "system" fn video_list_encode_frame1(
    this: *mut c_void,
    encoder: *mut c_void,
    heap: *mut c_void,
    input: *const c_void,
    output: *const c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if input.is_null() || output.is_null() {
        abort_capture("Direct3D 12 EncodeFrame1 received a null argument structure");
    }
    let (encoder_id, encoder_inner) =
        unsafe { resolve_kind(encoder, Kind::VideoEncoder, "EncodeFrame1 encoder") };
    let (heap_id, heap_inner) =
        unsafe { resolve_kind(heap, Kind::VideoEncoderHeap, "EncodeFrame1 heap") };
    let codec = native_encoder_codec(encoder_inner);
    let model_input = match encode_abi::encode_input1_from_windows(
        unsafe { &*input.cast::<encode_abi::EncodeFrameInputArguments1>() },
        codec,
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_output = match encode_abi::encode_output1_from_windows(
        unsafe { &*output.cast::<encode_abi::EncodeFrameOutputArguments1>() },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let mut arena = encode_abi::NativeArena::default();
    let native_input = match encode_abi::encode_input1_to_windows(
        &model_input,
        &inner_pointer_for_model,
        &mut arena,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let native_output = match encode_abi::encode_output1_to_windows(
        &model_output,
        &inner_pointer_for_model,
        &inner_pointer_for_fence,
        &mut arena,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const encode_abi::EncodeFrameInputArguments1,
        *const encode_abi::EncodeFrameOutputArguments1,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_ENCODE_LIST3_SLOTS) };
    unsafe {
        call(
            wrapper.inner,
            encoder_inner,
            heap_inner,
            &native_input,
            &native_output,
        )
    };
    drop(arena);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoEncodeFrame1 {
            encoder: encoder_id,
            heap: heap_id,
            output: model_output,
            input: model_input,
        })
    });
}

unsafe extern "system" fn video_list_resolve_metadata(
    this: *mut c_void,
    input: *const D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS,
    output: *const D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if input.is_null() || output.is_null() {
        abort_capture(
            "Direct3D 12 ResolveEncoderOutputMetadata received a null argument structure",
        );
    }
    let model_input = match encode_abi::resolve_metadata_input_from_windows(
        unsafe { &*input },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_output = match encode_abi::resolve_metadata_output_from_windows(
        unsafe { &*output },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let mut arena = encode_abi::NativeArena::default();
    let native_input = match encode_abi::resolve_metadata_input_to_windows(
        &model_input,
        &inner_pointer_for_model,
        &mut arena,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let native_output = match encode_abi::resolve_metadata_output_to_windows(
        &model_output,
        &inner_pointer_for_model,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS,
        *const D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_ENCODE_RESOLVE_METADATA) };
    unsafe { call(wrapper.inner, &native_input, &native_output) };
    drop(arena);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoResolveEncoderOutputMetadata {
            input: model_input,
            output: model_output,
        })
    });
}

unsafe extern "system" fn video_list_resolve_metadata1(
    this: *mut c_void,
    input: *const c_void,
    output: *const c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if input.is_null() || output.is_null() {
        abort_capture(
            "Direct3D 12 ResolveEncoderOutputMetadata1 received a null argument structure",
        );
    }
    let model_input = match encode_abi::resolve_metadata_input1_from_windows(
        unsafe { &*input.cast::<encode_abi::ResolveMetadataInputArguments1>() },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_output = match encode_abi::resolve_metadata_output1_from_windows(
        unsafe { &*output.cast::<encode_abi::ResolveMetadataOutputArguments1>() },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let mut arena = encode_abi::NativeArena::default();
    let native_input = match encode_abi::resolve_metadata_input1_to_windows(
        &model_input,
        &inner_pointer_for_model,
        &mut arena,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let native_output = match encode_abi::resolve_metadata_output1_to_windows(
        &model_output,
        &inner_pointer_for_model,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const encode_abi::ResolveMetadataInputArguments1,
        *const encode_abi::ResolveMetadataOutputArguments1,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_ENCODE_LIST3_SLOTS + 1) };
    unsafe { call(wrapper.inner, &native_input, &native_output) };
    drop(arena);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoResolveEncoderOutputMetadata1 {
            input: model_input,
            output: model_output,
        })
    });
}

unsafe extern "system" fn video_list_resolve_input_layout(
    this: *mut c_void,
    input: *const c_void,
    output: *const c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if input.is_null() || output.is_null() {
        abort_capture("Direct3D 12 ResolveInputParamLayout received a null argument structure");
    }
    let model_input = match encode_abi::input_layout_input_from_windows(
        unsafe { &*input.cast::<encode_abi::ResolveInputLayoutInputArguments>() },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_output = match encode_abi::input_layout_output_from_windows(
        unsafe { &*output.cast::<encode_abi::ResolveInputLayoutOutputArguments>() },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let mut arena = encode_abi::NativeArena::default();
    let native_input = match encode_abi::input_layout_input_to_windows(
        &model_input,
        &inner_pointer_for_model,
        &mut arena,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let native_output =
        match encode_abi::input_layout_output_to_windows(&model_output, &inner_pointer_for_model) {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const encode_abi::ResolveInputLayoutInputArguments,
        *const encode_abi::ResolveInputLayoutOutputArguments,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_ENCODE_LIST3_SLOTS + 2) };
    unsafe { call(wrapper.inner, &native_input, &native_output) };
    drop(arena);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoResolveEncoderInputParamLayout {
            output: model_output,
            input: model_input,
        })
    });
}

unsafe extern "system" fn proxy_encoder_cpu_resolve(
    this: *mut c_void,
    input: *const encode_abi::ResolveMetadataCpuInputArguments,
    output: *const encode_abi::ResolveMetadataCpuOutputArguments,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if wrapper.kind != Kind::VideoEncoder {
        abort_capture("Direct3D 12 ResolveEncoderOutputMetadataCPU reached an untracked object");
    }
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const encode_abi::ResolveMetadataCpuInputArguments,
        *const encode_abi::ResolveMetadataCpuOutputArguments,
    ) -> HRESULT = unsafe { video_slot(wrapper.inner, encode_abi::VIDEO_ENCODER1_RESOLVE_CPU) };
    if input.is_null() || output.is_null() {
        return unsafe { call(wrapper.inner, input, output) };
    }
    let codec = native_encoder_codec(wrapper.inner);
    let model_input = match encode_abi::cpu_resolve_input_from_windows(
        codec,
        unsafe { &*input },
        &tracked_resource_id,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let mut arena = encode_abi::NativeArena::default();
    let native_input = match encode_abi::cpu_resolve_input_to_windows(
        codec,
        &model_input,
        &inner_pointer_for_model,
        &mut arena,
    ) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe { call(wrapper.inner, &native_input, output) };
    drop(arena);
    if result.0 >= 0 && !state().finished {
        let model_output = match encode_abi::cpu_resolve_output_from_windows(unsafe { &*output }) {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
        record_video_host_submission(md::Submission::VideoEncoderCpuResolve {
            encoder: ObjectId::from_raw(wrapper.object_id),
            input: model_input,
            output: model_output,
        });
    }
    result
}

unsafe extern "system" fn video_list_set_session(this: *mut c_void, session: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let (session_id, session_inner) = if session.is_null() {
        (None, std::ptr::null_mut())
    } else {
        unsafe { resolve_protected_session(session) }
    };
    let slot = video_list_slot(
        wrapper.kind,
        video_abi::VIDEO_LIST_SET_SESSION,
        video_abi::VIDEO_ENCODE_SET_SESSION,
    );
    unsafe {
        call_list_slot_generic(wrapper, slot, [session_inner as usize, 0, 0, 0, 0, 0]);
    }
    record_command(wrapper, |_| {
        Ok(md::Command::VideoSetProtectedSession {
            session: session_id,
        })
    });
}

fn video_list_slot(kind: Kind, common: usize, encode: usize) -> usize {
    if kind == Kind::VideoEncodeCommandList {
        encode
    } else {
        common
    }
}

unsafe fn push_commands(wrapper: &Wrapper, commands: Vec<md::Command>) {
    let stack = {
        let mut guard = state();
        if guard.finished {
            return;
        }
        guard.capture_stack()
    };
    let mut target = wrapper
        .commands
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut stacks = wrapper
        .command_stacks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for command in commands {
        target.push(command);
        stacks.push(stack);
    }
}

unsafe extern "system" fn video_list_reset(this: *mut c_void, allocator: *mut c_void) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let call: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_RESET) };
    let result = unsafe { call(wrapper.inner, allocator) };
    if result.0 >= 0 {
        wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        wrapper
            .command_stacks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
    result
}

unsafe extern "system" fn video_list_clear_state(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let call: unsafe extern "system" fn(*mut c_void) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_CLEAR_STATE) };
    unsafe { call(wrapper.inner) };
    record_command(wrapper, |_| Ok(md::Command::ClearState { pipeline: None }));
}

unsafe extern "system" fn video_list_resource_barrier(
    this: *mut c_void,
    count: u32,
    barriers: *const D3D12_RESOURCE_BARRIER,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if barriers.is_null() || count == 0 {
        return;
    }
    let (patched, model) = parse_resource_barriers(barriers, count);
    let call: unsafe extern "system" fn(*mut c_void, u32, *const D3D12_RESOURCE_BARRIER) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_RESOURCE_BARRIER) };
    unsafe { call(wrapper.inner, patched.len() as u32, patched.as_ptr()) };
    unsafe {
        push_commands(
            wrapper,
            model.into_iter().map(md::Command::Barrier).collect(),
        )
    };
}

unsafe extern "system" fn video_list_discard_resource(
    this: *mut c_void,
    resource: *mut c_void,
    region: *const D3D12_DISCARD_REGION,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_id, resource_inner) = unsafe { resolve_resource(resource) };
    let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *const D3D12_DISCARD_REGION) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_DISCARD_RESOURCE) };
    unsafe { call(wrapper.inner, resource_inner, region) };
    let model_region = if region.is_null() {
        None
    } else {
        let source = unsafe { &*region };
        let rects = if source.NumRects == 0 {
            Vec::new()
        } else {
            if source.pRects.is_null() {
                abort_capture("Direct3D 12 DiscardResource received null rectangles");
            }
            unsafe { std::slice::from_raw_parts(source.pRects, source.NumRects as usize) }
                .iter()
                .map(|rect| md::Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                })
                .collect()
        };
        Some(md::DiscardRegion {
            rects,
            first_subresource: source.FirstSubresource,
            num_subresources: source.NumSubresources,
        })
    };
    record_command(wrapper, |_| {
        Ok(md::Command::DiscardResource {
            resource: resource_id,
            region: model_region.clone(),
        })
    });
}

unsafe extern "system" fn video_list_begin_query(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    index: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let call: unsafe extern "system" fn(*mut c_void, *mut c_void, D3D12_QUERY_TYPE, u32) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_BEGIN_QUERY) };
    unsafe { call(wrapper.inner, heap_inner, query_type, index) };
    record_command(wrapper, |guard| {
        guard.query_types.insert(heap_id.raw(), query_type.0 as u32);
        Ok(md::Command::BeginQuery {
            heap: heap_id,
            query_type: query_type.0 as u32,
            index,
        })
    });
}

unsafe extern "system" fn video_list_end_query(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    index: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let call: unsafe extern "system" fn(*mut c_void, *mut c_void, D3D12_QUERY_TYPE, u32) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_END_QUERY) };
    unsafe { call(wrapper.inner, heap_inner, query_type, index) };
    record_command(wrapper, |guard| {
        guard.query_types.insert(heap_id.raw(), query_type.0 as u32);
        Ok(md::Command::EndQuery {
            heap: heap_id,
            query_type: query_type.0 as u32,
            index,
        })
    });
}

unsafe extern "system" fn video_list_resolve_query_data(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    start_index: u32,
    query_count: u32,
    destination: *mut c_void,
    destination_offset: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        D3D12_QUERY_TYPE,
        u32,
        u32,
        *mut c_void,
        u64,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_RESOLVE_QUERY_DATA) };
    unsafe {
        call(
            wrapper.inner,
            heap_inner,
            query_type,
            start_index,
            query_count,
            destination_inner,
            destination_offset,
        )
    };
    record_command(wrapper, |guard| {
        guard.query_types.insert(heap_id.raw(), query_type.0 as u32);
        Ok(md::Command::ResolveQueryData {
            heap: heap_id,
            query_type: query_type.0 as u32,
            start_index,
            query_count,
            destination: destination_id,
            destination_offset,
        })
    });
}

unsafe extern "system" fn video_list_set_predication(
    this: *mut c_void,
    buffer: *mut c_void,
    offset: u64,
    operation: D3D12_PREDICATION_OP,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (buffer_id, buffer_inner) = if buffer.is_null() {
        (None, std::ptr::null_mut())
    } else {
        let (id, inner) = unsafe { resolve_resource(buffer) };
        (Some(id), inner)
    };
    let call: unsafe extern "system" fn(*mut c_void, *mut c_void, u64, D3D12_PREDICATION_OP) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_SET_PREDICATION) };
    unsafe { call(wrapper.inner, buffer_inner, offset, operation) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetPredication {
            buffer: buffer_id,
            offset,
            operation: operation.0 as u32,
        })
    });
}

unsafe extern "system" fn video_list_set_marker(
    this: *mut c_void,
    metadata: u32,
    data: *const c_void,
    size: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let call: unsafe extern "system" fn(*mut c_void, u32, *const c_void, u32) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_SET_MARKER) };
    unsafe { call(wrapper.inner, metadata, data, size) };
    let bytes = match marker_bytes(data, size) {
        Ok(bytes) => bytes,
        Err(message) => abort_capture(&message),
    };
    record_command(wrapper, |_| {
        Ok(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::Set,
            metadata,
            data: bytes,
        }))
    });
}

unsafe extern "system" fn video_list_begin_event(
    this: *mut c_void,
    metadata: u32,
    data: *const c_void,
    size: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let call: unsafe extern "system" fn(*mut c_void, u32, *const c_void, u32) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_BEGIN_EVENT) };
    unsafe { call(wrapper.inner, metadata, data, size) };
    let bytes = match marker_bytes(data, size) {
        Ok(bytes) => bytes,
        Err(message) => abort_capture(&message),
    };
    record_command(wrapper, |_| {
        Ok(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::Begin,
            metadata,
            data: bytes,
        }))
    });
}

unsafe extern "system" fn video_list_end_event(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let call: unsafe extern "system" fn(*mut c_void) =
        unsafe { video_slot(wrapper.inner, video_abi::VIDEO_LIST_END_EVENT) };
    unsafe { call(wrapper.inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::End,
            metadata: 0,
            data: Vec::new(),
        }))
    });
}

unsafe extern "system" fn video_list_write_buffer_immediate(
    this: *mut c_void,
    count: u32,
    parameters: *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER,
    modes: *const D3D12_WRITEBUFFERIMMEDIATE_MODE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let slot = video_list_slot(
        wrapper.kind,
        video_abi::VIDEO_LIST_WRITE_BUFFER_IMMEDIATE,
        video_abi::VIDEO_ENCODE_WRITE_BUFFER_IMMEDIATE,
    );
    let call: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER,
        *const D3D12_WRITEBUFFERIMMEDIATE_MODE,
    ) = unsafe { video_slot(wrapper.inner, slot) };
    unsafe { call(wrapper.inner, count, parameters, modes) };
    let source = if count == 0 {
        &[][..]
    } else {
        if parameters.is_null() {
            abort_capture("Direct3D 12 WriteBufferImmediate received a null parameter array");
        }
        unsafe { std::slice::from_raw_parts(parameters, count as usize) }
    };
    let model_modes = if count == 0 || modes.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(modes, count as usize) }
            .iter()
            .map(|mode| mode.0 as u32)
            .collect()
    };
    record_command(wrapper, |guard| {
        let mut values = Vec::with_capacity(source.len());
        for parameter in source {
            let (resource, offset) = guard.resolve_gpu_address(parameter.Dest)?;
            values.push(md::BufferImmediateWrite {
                resource,
                offset,
                value: parameter.Value,
            });
        }
        Ok(md::Command::WriteBufferImmediate {
            values,
            modes: model_modes,
        })
    });
}

unsafe extern "system" fn video_list_barrier(
    this: *mut c_void,
    count: u32,
    groups: *const D3D12_BARRIER_GROUP,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if count == 0 {
        return;
    }
    let prepared = unsafe { prepare_enhanced_barriers(count, groups) };
    let slot = video_list_slot(
        wrapper.kind,
        video_abi::VIDEO_LIST_BARRIER,
        video_abi::VIDEO_ENCODE_BARRIER,
    );
    let call: unsafe extern "system" fn(*mut c_void, u32, *const D3D12_BARRIER_GROUP) =
        unsafe { video_slot(wrapper.inner, slot) };
    unsafe {
        call(
            wrapper.inner,
            prepared.groups.len() as u32,
            prepared.groups.as_ptr().cast(),
        )
    };
    let PreparedBarriers {
        model,
        groups: _groups,
        _globals,
        _textures,
        _buffers,
        _descriptor_heaps,
    } = prepared;
    record_command(wrapper, |_| {
        Ok(md::Command::EnhancedBarriers { barriers: model })
    });
}

fn barrier_slots(kind: Kind) -> (usize, usize) {
    match kind {
        Kind::VideoDecodeCommandList => (
            video_abi::VIDEO_DECODE_WAIT_BARRIER,
            video_abi::VIDEO_DECODE_SIGNAL_BARRIER,
        ),
        Kind::VideoProcessCommandList => (
            video_abi::VIDEO_PROCESS_WAIT_BARRIER,
            video_abi::VIDEO_PROCESS_SIGNAL_BARRIER,
        ),
        Kind::VideoEncodeCommandList => (
            video_abi::VIDEO_ENCODE_WAIT_BARRIER,
            video_abi::VIDEO_ENCODE_SIGNAL_BARRIER,
        ),
        _ => abort_capture("Direct3D 12 fence barrier requested on an unsupported video list kind"),
    }
}

unsafe extern "system" fn video_list_wait_barrier(
    this: *mut c_void,
    barrier_group_count: u32,
    barrier_groups: *const D3D12_BARRIER_GROUP,
    fence_count: u32,
    fences: *const *mut c_void,
    fence_values: *const u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let prepared = unsafe { prepare_enhanced_barriers(barrier_group_count, barrier_groups) };
    if fence_count != 0 && (fences.is_null() || fence_values.is_null()) {
        abort_capture("Direct3D 12 WaitBarrier received a null fence array");
    }
    let mut model_fences = Vec::with_capacity(fence_count as usize);
    let mut fence_inners = Vec::with_capacity(fence_count as usize);
    for index in 0..fence_count as usize {
        let (fence, inner) = unsafe { resolve_fence(*fences.add(index)) };
        let value = unsafe { *fence_values.add(index) };
        model_fences.push(md::FenceWait { fence, value });
        fence_inners.push(inner);
    }
    let group_pointer = if prepared.groups.is_empty() {
        std::ptr::null()
    } else {
        prepared.groups.as_ptr().cast()
    };
    let fence_pointer = if fence_inners.is_empty() {
        std::ptr::null()
    } else {
        fence_inners.as_ptr()
    };
    let slot = barrier_slots(wrapper.kind).0;
    let call: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const c_void,
        u32,
        *const *mut c_void,
        *const u64,
    ) = unsafe { video_slot(wrapper.inner, slot) };
    unsafe {
        call(
            wrapper.inner,
            prepared.groups.len() as u32,
            group_pointer,
            fence_count,
            fence_pointer,
            if fence_count == 0 {
                std::ptr::null()
            } else {
                fence_values
            },
        )
    };
    let PreparedBarriers {
        model,
        groups: _groups,
        _globals,
        _textures,
        _buffers,
        _descriptor_heaps,
    } = prepared;
    record_command(wrapper, |_| {
        Ok(md::Command::FenceWaitBarrier {
            barriers: model,
            fences: model_fences,
        })
    });
}

unsafe extern "system" fn video_list_signal_barrier(
    this: *mut c_void,
    barrier_group_count: u32,
    barrier_groups: *const D3D12_BARRIER_GROUP,
    fence: *mut c_void,
    value: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (fence_id, fence_inner) = unsafe { resolve_fence(fence) };
    let prepared = unsafe { prepare_enhanced_barriers(barrier_group_count, barrier_groups) };
    let group_pointer = if prepared.groups.is_empty() {
        std::ptr::null()
    } else {
        prepared.groups.as_ptr().cast()
    };
    let slot = barrier_slots(wrapper.kind).1;
    let call: unsafe extern "system" fn(*mut c_void, u32, *const c_void, *mut c_void, u64) =
        unsafe { video_slot(wrapper.inner, slot) };
    unsafe {
        call(
            wrapper.inner,
            prepared.groups.len() as u32,
            group_pointer,
            fence_inner,
            value,
        )
    };
    let PreparedBarriers {
        model,
        groups: _groups,
        _globals,
        _textures,
        _buffers,
        _descriptor_heaps,
    } = prepared;
    record_command(wrapper, |_| {
        Ok(md::Command::FenceSignalBarrier {
            barriers: model,
            fence: fence_id,
            value,
        })
    });
}

unsafe fn unwrap_process_streams(
    streams: &[D3D12_VIDEO_PROCESS_INPUT_STREAM; 2],
    buffers: &mut NativeBuffers,
) -> (
    [md::VideoProcessInputStream; 2],
    [D3D12_VIDEO_PROCESS_INPUT_STREAM; 2],
) {
    let mut model = [
        md::VideoProcessInputStream {
            texture: None,
            subresource: 0,
            past_frames: Vec::new(),
            future_frames: Vec::new(),
        },
        md::VideoProcessInputStream {
            texture: None,
            subresource: 0,
            past_frames: Vec::new(),
            future_frames: Vec::new(),
        },
    ];
    let mut native = [
        D3D12_VIDEO_PROCESS_INPUT_STREAM::default(),
        D3D12_VIDEO_PROCESS_INPUT_STREAM::default(),
    ];
    for index in 0..2 {
        let source = &streams[index];
        let (texture_id, texture_inner) =
            unsafe { resolve_optional_resource_pair(option_raw(&source.pTexture2D)) };
        let mut past_model = Vec::new();
        let mut past_inners = Vec::new();
        let past_count = source.ReferenceSet.NumPastFrames;
        if past_count != 0 {
            if source.ReferenceSet.ppPastFrames.is_null()
                || source.ReferenceSet.pPastSubresources.is_null()
            {
                abort_capture(
                    "Direct3D 12 ProcessFrames input reference set has null past frame arrays",
                );
            }
            for frame_index in 0..past_count as usize {
                let raw = unsafe {
                    *(source.ReferenceSet.ppPastFrames.add(frame_index) as *const *mut c_void)
                };
                let (id, inner) = unsafe { resolve_optional_resource_pair(raw) };
                let subresource =
                    unsafe { *source.ReferenceSet.pPastSubresources.add(frame_index) };
                past_inners.push(inner);
                past_model.push(md::VideoProcessSubresource {
                    texture: id,
                    subresource,
                });
            }
        }
        let mut future_model = Vec::new();
        let mut future_inners = Vec::new();
        let future_count = source.ReferenceSet.NumFutureFrames;
        if future_count != 0 {
            if source.ReferenceSet.ppFutureFrames.is_null()
                || source.ReferenceSet.pFutureSubresources.is_null()
            {
                abort_capture(
                    "Direct3D 12 ProcessFrames input reference set has null future frame arrays",
                );
            }
            for frame_index in 0..future_count as usize {
                let raw = unsafe {
                    *(source.ReferenceSet.ppFutureFrames.add(frame_index) as *const *mut c_void)
                };
                let (id, inner) = unsafe { resolve_optional_resource_pair(raw) };
                let subresource =
                    unsafe { *source.ReferenceSet.pFutureSubresources.add(frame_index) };
                future_inners.push(inner);
                future_model.push(md::VideoProcessSubresource {
                    texture: id,
                    subresource,
                });
            }
        }
        let past_subresources = past_model.iter().map(|frame| frame.subresource).collect();
        let future_subresources = future_model.iter().map(|frame| frame.subresource).collect();
        let past_textures = buffers.pointer_array(past_inners);
        let past_subresources = buffers.u32_array(past_subresources);
        let future_textures = buffers.pointer_array(future_inners);
        let future_subresources = buffers.u32_array(future_subresources);
        let patched = D3D12_VIDEO_PROCESS_INPUT_STREAM {
            pTexture2D: resource_manually(texture_inner),
            Subresource: source.Subresource,
            ReferenceSet: D3D12_VIDEO_PROCESS_REFERENCE_SET {
                NumPastFrames: past_count,
                ppPastFrames: past_textures.cast(),
                pPastSubresources: past_subresources,
                NumFutureFrames: future_count,
                ppFutureFrames: future_textures.cast(),
                pFutureSubresources: future_subresources,
            },
        };
        native[index] = patched;
        model[index] = md::VideoProcessInputStream {
            texture: texture_id,
            subresource: source.Subresource,
            past_frames: past_model,
            future_frames: future_model,
        };
    }
    (model, native)
}

unsafe fn unwrap_process_output(
    source: &D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
) -> (
    md::VideoProcessOutputArguments,
    D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
) {
    let mut model_streams = [
        md::VideoProcessSubresource {
            texture: None,
            subresource: 0,
        },
        md::VideoProcessSubresource {
            texture: None,
            subresource: 0,
        },
    ];
    let mut native = D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS::default();
    for index in 0..2 {
        let source_stream = &source.OutputStream[index];
        let (texture_id, texture_inner) =
            unsafe { resolve_optional_resource_pair(option_raw(&source_stream.pTexture2D)) };
        native.OutputStream[index].pTexture2D = resource_manually(texture_inner);
        native.OutputStream[index].Subresource = source_stream.Subresource;
        model_streams[index] = md::VideoProcessSubresource {
            texture: texture_id,
            subresource: source_stream.Subresource,
        };
    }
    native.TargetRectangle = source.TargetRectangle;
    (
        md::VideoProcessOutputArguments {
            streams: model_streams,
            target_rectangle: video_abi::rect_from_windows(source.TargetRectangle),
        },
        native,
    )
}

unsafe fn unwrap_lut(
    source: &video_abi::ProcessTransformLut,
) -> (md::VideoLutTransform, video_abi::ProcessTransformLut) {
    let (one_d, one_d_inner) = unsafe { resolve_optional_resource_pair(source.transform_1dlut) };
    let (spacing, spacing_inner) =
        unsafe { resolve_optional_resource_pair(source.input_spacing_1dlut) };
    let (three_d, three_d_inner) =
        unsafe { resolve_optional_resource_pair(source.transform_3dlut) };
    let model = md::VideoLutTransform {
        configuration: video_abi::lut_configuration_from_windows(&source.configuration),
        update_flags: source.update_flags,
        csc_matrix: source.csc_matrix,
        transform_1dlut: one_d,
        subresource_1dlut: source.subresource_1dlut,
        input_spacing_1dlut: spacing,
        subresource_input_spacing_1dlut: source.subresource_input_spacing_1dlut,
        transform_3dlut: three_d,
    };
    let mut patched = *source;
    patched.transform_1dlut = one_d_inner;
    patched.input_spacing_1dlut = spacing_inner;
    patched.transform_3dlut = three_d_inner;
    (model, patched)
}

unsafe fn parse_decode_input(
    source: &D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
    buffers: &mut NativeBuffers,
) -> (
    md::VideoDecodeInputArguments,
    D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
) {
    if source.NumFrameArguments > 10 {
        abort_capture("Direct3D 12 DecodeFrame received more than 10 frame arguments");
    }
    let mut arguments = Vec::with_capacity(source.NumFrameArguments as usize);
    let mut patched_arguments = [D3D12_VIDEO_DECODE_FRAME_ARGUMENT::default(); 10];
    for index in 0..source.NumFrameArguments as usize {
        let argument = &source.FrameArguments[index];
        let data = if argument.Size == 0 {
            Vec::new()
        } else {
            if argument.pData.is_null() {
                abort_capture(
                    "Direct3D 12 DecodeFrame received a null frame argument data pointer",
                );
            }
            unsafe {
                std::slice::from_raw_parts(argument.pData.cast::<u8>(), argument.Size as usize)
            }
            .to_vec()
        };
        let (pointer, size) = buffers.blob(data.clone());
        patched_arguments[index] = D3D12_VIDEO_DECODE_FRAME_ARGUMENT {
            Type: argument.Type,
            Size: size,
            pData: pointer,
        };
        arguments.push(md::VideoDecodeFrameArgument {
            argument_type: argument.Type.0,
            data,
        });
    }
    let reference_count = source.ReferenceFrames.NumTexture2Ds;
    let mut reference_model = Vec::with_capacity(reference_count as usize);
    let mut reference_textures = Vec::with_capacity(reference_count as usize);
    let mut subresources = Vec::with_capacity(reference_count as usize);
    if reference_count != 0 {
        if source.ReferenceFrames.ppTexture2Ds.is_null()
            || source.ReferenceFrames.pSubresources.is_null()
        {
            abort_capture("Direct3D 12 DecodeFrame reference frames have null arrays");
        }
        for index in 0..reference_count as usize {
            let raw =
                unsafe { *(source.ReferenceFrames.ppTexture2Ds.add(index) as *const *mut c_void) };
            let (texture, inner) = unsafe { resolve_optional_resource_pair(raw) };
            let subresource = unsafe { *source.ReferenceFrames.pSubresources.add(index) };
            reference_textures.push(inner);
            subresources.push(subresource);
            reference_model.push(md::VideoDecodeReferenceFrame {
                texture,
                subresource,
            });
        }
    }
    let heaps = if source.ReferenceFrames.ppHeaps.is_null() {
        None
    } else {
        let mut model = Vec::with_capacity(reference_count as usize);
        let mut inners = Vec::with_capacity(reference_count as usize);
        for index in 0..reference_count as usize {
            let raw = unsafe { *(source.ReferenceFrames.ppHeaps.add(index) as *const *mut c_void) };
            let (heap, inner) = unsafe {
                resolve_optional_kind(raw, Kind::VideoDecoderHeap, "DecodeFrame reference heap")
            };
            model.push(heap);
            inners.push(inner);
        }
        Some((model, inners))
    };
    let (bitstream_buffer, bitstream_inner) =
        unsafe { resolve_optional_resource_pair(option_raw(&source.CompressedBitstream.pBuffer)) };
    let heap_pointer = {
        let value: &Option<ID3D12VideoDecoderHeap> = &source.pHeap;
        value
            .as_ref()
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let (heap_id, heap_inner) = unsafe {
        resolve_optional_kind(
            heap_pointer,
            Kind::VideoDecoderHeap,
            "DecodeFrame decoder heap",
        )
    };
    let reference_heaps = heaps.as_ref().map(|(model, _)| model.clone());
    let reference_heap_pointers = match &heaps {
        Some((_, inners)) => buffers.pointer_array(inners.clone()),
        None => std::ptr::null_mut(),
    };
    let reference_texture_ptr = buffers.pointer_array(reference_textures);
    let reference_subresource_ptr = buffers.u32_array(subresources);
    let patched = D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS {
        NumFrameArguments: source.NumFrameArguments,
        FrameArguments: patched_arguments,
        ReferenceFrames: D3D12_VIDEO_DECODE_REFERENCE_FRAMES {
            NumTexture2Ds: reference_count,
            ppTexture2Ds: reference_texture_ptr.cast(),
            pSubresources: reference_subresource_ptr,
            ppHeaps: reference_heap_pointers.cast(),
        },
        CompressedBitstream: D3D12_VIDEO_DECODE_COMPRESSED_BITSTREAM {
            pBuffer: resource_manually(bitstream_inner),
            Offset: source.CompressedBitstream.Offset,
            Size: source.CompressedBitstream.Size,
        },
        pHeap: decoder_heap_manually(heap_inner),
    };
    let model = md::VideoDecodeInputArguments {
        frame_arguments: arguments,
        reference_frames: reference_model,
        reference_heaps,
        compressed_bitstream: md::VideoDecodeCompressedBitstream {
            buffer: bitstream_buffer,
            offset: source.CompressedBitstream.Offset,
            size: source.CompressedBitstream.Size,
        },
        heap: heap_id,
    };
    (model, patched)
}

unsafe fn unwrap_decode_output(
    source: &D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS,
) -> (
    md::VideoDecodeOutputArguments,
    D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS,
) {
    let (texture, texture_inner) =
        unsafe { resolve_optional_resource_pair(option_raw(&source.pOutputTexture2D)) };
    let (reference, reference_inner) = unsafe {
        resolve_optional_resource_pair(option_raw(&source.ConversionArguments.pReferenceTexture2D))
    };
    let conversion = md::VideoDecodeConversion {
        enable: source.ConversionArguments.Enable.as_bool(),
        reference_texture: reference,
        reference_subresource: source.ConversionArguments.ReferenceSubresource,
        output_color_space: source.ConversionArguments.OutputColorSpace.0,
        decode_color_space: source.ConversionArguments.DecodeColorSpace.0,
        output_width: 0,
        output_height: 0,
    };
    let native_conversion = D3D12_VIDEO_DECODE_CONVERSION_ARGUMENTS {
        Enable: windows::core::BOOL::from(conversion.enable),
        pReferenceTexture2D: resource_manually(reference_inner),
        ReferenceSubresource: conversion.reference_subresource,
        OutputColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
            conversion.output_color_space,
        ),
        DecodeColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
            conversion.decode_color_space,
        ),
    };
    let native = D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS {
        pOutputTexture2D: resource_manually(texture_inner),
        OutputSubresource: source.OutputSubresource,
        ConversionArguments: native_conversion,
    };
    (
        md::VideoDecodeOutputArguments {
            texture,
            subresource: source.OutputSubresource,
            conversion,
            histograms: None,
        },
        native,
    )
}

unsafe fn unwrap_decode_output1(
    source: &D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS1,
) -> (
    md::VideoDecodeOutputArguments,
    D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS1,
) {
    let (texture, texture_inner) =
        unsafe { resolve_optional_resource_pair(option_raw(&source.pOutputTexture2D)) };
    let (reference, reference_inner) = unsafe {
        resolve_optional_resource_pair(option_raw(&source.ConversionArguments.pReferenceTexture2D))
    };
    let conversion = md::VideoDecodeConversion {
        enable: source.ConversionArguments.Enable.as_bool(),
        reference_texture: reference,
        reference_subresource: source.ConversionArguments.ReferenceSubresource,
        output_color_space: source.ConversionArguments.OutputColorSpace.0,
        decode_color_space: source.ConversionArguments.DecodeColorSpace.0,
        output_width: source.ConversionArguments.OutputWidth,
        output_height: source.ConversionArguments.OutputHeight,
    };
    let mut histograms = Vec::with_capacity(4);
    let mut native_histograms: [D3D12_VIDEO_DECODE_OUTPUT_HISTOGRAM; 4] =
        std::array::from_fn(|_| D3D12_VIDEO_DECODE_OUTPUT_HISTOGRAM::default());
    for index in 0..4 {
        let source_histogram = &source.Histograms[index];
        let (buffer, inner) =
            unsafe { resolve_optional_resource_pair(option_raw(&source_histogram.pBuffer)) };
        histograms.push(md::VideoDecodeHistogram {
            offset: source_histogram.Offset,
            buffer,
        });
        native_histograms[index] = D3D12_VIDEO_DECODE_OUTPUT_HISTOGRAM {
            Offset: source_histogram.Offset,
            pBuffer: resource_manually(inner),
        };
    }
    let native = D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS1 {
        pOutputTexture2D: resource_manually(texture_inner),
        OutputSubresource: source.OutputSubresource,
        ConversionArguments: D3D12_VIDEO_DECODE_CONVERSION_ARGUMENTS1 {
            Enable: windows::core::BOOL::from(conversion.enable),
            pReferenceTexture2D: resource_manually(reference_inner),
            ReferenceSubresource: conversion.reference_subresource,
            OutputColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
                conversion.output_color_space,
            ),
            DecodeColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
                conversion.decode_color_space,
            ),
            OutputWidth: conversion.output_width,
            OutputHeight: conversion.output_height,
        },
        Histograms: native_histograms,
    };
    (
        md::VideoDecodeOutputArguments {
            texture,
            subresource: source.OutputSubresource,
            conversion,
            histograms: Some(histograms),
        },
        native,
    )
}

unsafe extern "system" fn video_decode_frame(
    this: *mut c_void,
    decoder: *mut c_void,
    output: *const D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS,
    input: *const D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if output.is_null() || input.is_null() {
        abort_capture("Direct3D 12 DecodeFrame received a null stream argument");
    }
    let (decoder_id, decoder_inner) =
        unsafe { resolve_kind(decoder, Kind::VideoDecoder, "DecodeFrame") };
    let mut buffers = NativeBuffers::default();
    let (model_input, native_input) = unsafe { parse_decode_input(&*input, &mut buffers) };
    let (model_output, native_output) = unsafe { unwrap_decode_output(&*output) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS,
        *const D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_DECODE_FRAME) };
    unsafe { call(wrapper.inner, decoder_inner, &native_output, &native_input) };
    drop(buffers);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoDecodeFrame {
            decoder: decoder_id,
            output: model_output,
            input: model_input,
        })
    });
}

unsafe extern "system" fn video_decode_frame1(
    this: *mut c_void,
    decoder: *mut c_void,
    output: *const D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS1,
    input: *const D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if output.is_null() || input.is_null() {
        abort_capture("Direct3D 12 DecodeFrame1 received a null stream argument");
    }
    let (decoder_id, decoder_inner) =
        unsafe { resolve_kind(decoder, Kind::VideoDecoder, "DecodeFrame1") };
    let mut buffers = NativeBuffers::default();
    let (model_input, native_input) = unsafe { parse_decode_input(&*input, &mut buffers) };
    let (model_output, native_output) = unsafe { unwrap_decode_output1(&*output) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS1,
        *const D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_DECODE_FRAME1) };
    unsafe { call(wrapper.inner, decoder_inner, &native_output, &native_input) };
    drop(buffers);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoDecodeFrame {
            decoder: decoder_id,
            output: model_output,
            input: model_input,
        })
    });
}

struct ProcessInputModel {
    streams: [md::VideoProcessInputStream; 2],
    native: [D3D12_VIDEO_PROCESS_INPUT_STREAM; 2],
    transform: md::VideoProcessTransform,
    flags: u32,
    rate: md::VideoProcessInputRate,
    filter_levels: [i32; 32],
    alpha_blending: md::VideoProcessAlphaBlending,
    field_type: i32,
}

unsafe fn parse_process_common(
    streams: &[D3D12_VIDEO_PROCESS_INPUT_STREAM; 2],
    transform: &D3D12_VIDEO_PROCESS_TRANSFORM,
    flags: D3D12_VIDEO_PROCESS_INPUT_STREAM_FLAGS,
    rate: &D3D12_VIDEO_PROCESS_INPUT_STREAM_RATE,
    filter_levels: &[i32; 32],
    alpha_blending: &D3D12_VIDEO_PROCESS_ALPHA_BLENDING,
    field_type: i32,
    buffers: &mut NativeBuffers,
) -> ProcessInputModel {
    let (streams_model, streams_native) = unsafe { unwrap_process_streams(streams, buffers) };
    let mut model_filter = [0i32; 32];
    model_filter.copy_from_slice(filter_levels);
    ProcessInputModel {
        streams: streams_model,
        native: streams_native,
        transform: video_abi::transform_from_windows(transform),
        flags: video_abi::flags_to_i32(flags),
        rate: video_abi::input_rate_from_windows(rate),
        filter_levels: model_filter,
        alpha_blending: video_abi::alpha_blending_from_windows(alpha_blending),
        field_type,
    }
}

unsafe fn build_process_input_model(
    common: &ProcessInputModel,
    lut: Option<md::VideoLutTransform>,
) -> md::VideoProcessInputArguments {
    md::VideoProcessInputArguments {
        streams: common.streams.clone(),
        transform: common.transform,
        flags: common.flags,
        rate: common.rate,
        filter_levels: common.filter_levels,
        alpha_blending: common.alpha_blending,
        field_type: common.field_type,
        lut,
    }
}

unsafe extern "system" fn video_process_frames(
    this: *mut c_void,
    processor: *mut c_void,
    output: *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
    input_count: u32,
    inputs: *const D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if output.is_null() || (input_count != 0 && inputs.is_null()) {
        abort_capture("Direct3D 12 ProcessFrames received a null stream argument");
    }
    let (processor_id, processor_inner) =
        unsafe { resolve_kind(processor, Kind::VideoProcessor, "ProcessFrames") };
    let (model_output, native_output) = unsafe { unwrap_process_output(&*output) };
    let sources = if input_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(inputs, input_count as usize) }
    };
    let mut buffers = Vec::with_capacity(sources.len());
    let mut native_inputs = Vec::with_capacity(sources.len());
    let mut model_inputs = Vec::with_capacity(sources.len());
    for source in sources {
        let mut storage = NativeBuffers::default();
        let common = unsafe {
            parse_process_common(
                &source.InputStream,
                &source.Transform,
                source.Flags,
                &source.RateInfo,
                &source.FilterLevels,
                &source.AlphaBlending,
                0,
                &mut storage,
            )
        };
        let mut native = D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS::default();
        let model_input = unsafe { build_process_input_model(&common, None) };
        native.InputStream = common.native;
        native.Transform = video_abi::transform_to_windows(&common.transform);
        native.Flags = video_abi::flags_from_u32(common.flags);
        native.RateInfo = video_abi::input_rate_to_windows(&common.rate);
        native.FilterLevels = common.filter_levels;
        native.AlphaBlending = video_abi::alpha_blending_to_windows(&common.alpha_blending);
        native_inputs.push(native);
        model_inputs.push(model_input);
        buffers.push(storage);
    }
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
        u32,
        *const D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_PROCESS_FRAMES) };
    unsafe {
        call(
            wrapper.inner,
            processor_inner,
            &native_output,
            native_inputs.len() as u32,
            if native_inputs.is_empty() {
                std::ptr::null()
            } else {
                native_inputs.as_ptr()
            },
        )
    };
    drop(buffers);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoProcessFrames {
            processor: processor_id,
            output: model_output,
            inputs: model_inputs,
        })
    });
}

unsafe extern "system" fn video_process_frames1(
    this: *mut c_void,
    processor: *mut c_void,
    output: *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
    input_count: u32,
    inputs: *const D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if output.is_null() || (input_count != 0 && inputs.is_null()) {
        abort_capture("Direct3D 12 ProcessFrames1 received a null stream argument");
    }
    let (processor_id, processor_inner) =
        unsafe { resolve_kind(processor, Kind::VideoProcessor, "ProcessFrames1") };
    let (model_output, native_output) = unsafe { unwrap_process_output(&*output) };
    let sources = if input_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(inputs, input_count as usize) }
    };
    let mut buffers = Vec::with_capacity(sources.len());
    let mut native_inputs = Vec::with_capacity(sources.len());
    let mut model_inputs = Vec::with_capacity(sources.len());
    for source in sources {
        let mut storage = NativeBuffers::default();
        let common = unsafe {
            parse_process_common(
                &source.InputStream,
                &source.Transform,
                source.Flags,
                &source.RateInfo,
                &source.FilterLevels,
                &source.AlphaBlending,
                source.FieldType.0,
                &mut storage,
            )
        };
        let mut native = D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1::default();
        let model_input = unsafe { build_process_input_model(&common, None) };
        native.InputStream = common.native;
        native.Transform = video_abi::transform_to_windows(&common.transform);
        native.Flags = video_abi::flags_from_u32(common.flags);
        native.RateInfo = video_abi::input_rate_to_windows(&common.rate);
        native.FilterLevels = common.filter_levels;
        native.AlphaBlending = video_abi::alpha_blending_to_windows(&common.alpha_blending);
        native.FieldType = D3D12_VIDEO_FIELD_TYPE(common.field_type);
        native_inputs.push(native);
        model_inputs.push(model_input);
        buffers.push(storage);
    }
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
        u32,
        *const D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_PROCESS_FRAMES1) };
    unsafe {
        call(
            wrapper.inner,
            processor_inner,
            &native_output,
            native_inputs.len() as u32,
            if native_inputs.is_empty() {
                std::ptr::null()
            } else {
                native_inputs.as_ptr()
            },
        )
    };
    drop(buffers);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoProcessFrames {
            processor: processor_id,
            output: model_output,
            inputs: model_inputs,
        })
    });
}

unsafe extern "system" fn video_process_frames2(
    this: *mut c_void,
    processor: *mut c_void,
    output: *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
    input_count: u32,
    inputs: *const video_abi::ProcessInputArguments2,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if output.is_null() || (input_count != 0 && inputs.is_null()) {
        abort_capture("Direct3D 12 ProcessFrames2 received a null stream argument");
    }
    let (processor_id, processor_inner) =
        unsafe { resolve_kind(processor, Kind::VideoProcessor, "ProcessFrames2") };
    let (model_output, native_output) = unsafe { unwrap_process_output(&*output) };
    let sources = if input_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(inputs, input_count as usize) }
    };
    let mut buffers = Vec::with_capacity(sources.len());
    let mut native_inputs = Vec::with_capacity(sources.len());
    let mut model_inputs = Vec::with_capacity(sources.len());
    for source in sources {
        let mut storage = NativeBuffers::default();
        let base = &source.base;
        let common = unsafe {
            parse_process_common(
                &base.InputStream,
                &base.Transform,
                base.Flags,
                &base.RateInfo,
                &base.FilterLevels,
                &base.AlphaBlending,
                base.FieldType.0,
                &mut storage,
            )
        };
        let (lut_model, lut_native) = unsafe { unwrap_lut(&source.lut_mode) };
        let model_input = unsafe { build_process_input_model(&common, Some(lut_model)) };
        let native_base = D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1 {
            InputStream: common.native,
            Transform: video_abi::transform_to_windows(&common.transform),
            Flags: video_abi::flags_from_u32(common.flags),
            RateInfo: video_abi::input_rate_to_windows(&common.rate),
            FilterLevels: common.filter_levels,
            AlphaBlending: video_abi::alpha_blending_to_windows(&common.alpha_blending),
            FieldType: D3D12_VIDEO_FIELD_TYPE(common.field_type),
        };
        native_inputs.push(video_abi::ProcessInputArguments2 {
            base: native_base,
            lut_mode: lut_native,
        });
        model_inputs.push(model_input);
        buffers.push(storage);
    }
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
        u32,
        *const video_abi::ProcessInputArguments2,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_PROCESS_FRAMES2) };
    unsafe {
        call(
            wrapper.inner,
            processor_inner,
            &native_output,
            native_inputs.len() as u32,
            if native_inputs.is_empty() {
                std::ptr::null()
            } else {
                native_inputs.as_ptr()
            },
        )
    };
    drop(buffers);
    record_command(wrapper, |_| {
        Ok(md::Command::VideoProcessFrames {
            processor: processor_id,
            output: model_output,
            inputs: model_inputs,
        })
    });
}

unsafe extern "system" fn video_encode_estimate_motion(
    this: *mut c_void,
    estimator: *mut c_void,
    output: *const D3D12_VIDEO_MOTION_ESTIMATOR_OUTPUT,
    input: *const D3D12_VIDEO_MOTION_ESTIMATOR_INPUT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if output.is_null() || input.is_null() {
        abort_capture("Direct3D 12 EstimateMotion received a null stream argument");
    }
    let (estimator_id, estimator_inner) =
        unsafe { resolve_kind(estimator, Kind::VideoMotionEstimator, "EstimateMotion") };
    let input_ref = unsafe { &*input };
    let output_ref = unsafe { &*output };
    let (input_texture, input_inner) =
        unsafe { resolve_optional_resource_pair(option_raw(&input_ref.pInputTexture2D)) };
    let (reference_texture, reference_inner) =
        unsafe { resolve_optional_resource_pair(option_raw(&input_ref.pReferenceTexture2D)) };
    let (hint_heap, hint_inner) = unsafe {
        resolve_optional_kind(
            option_raw_heap(&input_ref.pHintMotionVectorHeap),
            Kind::VideoMotionVectorHeap,
            "EstimateMotion hint heap",
        )
    };
    let (vector_heap, vector_inner) = unsafe {
        resolve_optional_kind(
            option_raw_heap(&output_ref.pMotionVectorHeap),
            Kind::VideoMotionVectorHeap,
            "EstimateMotion output heap",
        )
    };
    let native_input = D3D12_VIDEO_MOTION_ESTIMATOR_INPUT {
        pInputTexture2D: resource_manually(input_inner),
        InputSubresourceIndex: input_ref.InputSubresourceIndex,
        pReferenceTexture2D: resource_manually(reference_inner),
        ReferenceSubresourceIndex: input_ref.ReferenceSubresourceIndex,
        pHintMotionVectorHeap: motion_vector_heap_manually(hint_inner),
    };
    let native_output = D3D12_VIDEO_MOTION_ESTIMATOR_OUTPUT {
        pMotionVectorHeap: motion_vector_heap_manually(vector_inner),
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_MOTION_ESTIMATOR_OUTPUT,
        *const D3D12_VIDEO_MOTION_ESTIMATOR_INPUT,
    ) = unsafe { video_slot(wrapper.inner, video_abi::VIDEO_ENCODE_ESTIMATE_MOTION) };
    unsafe {
        call(
            wrapper.inner,
            estimator_inner,
            &native_output,
            &native_input,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::VideoEstimateMotion {
            estimator: estimator_id,
            output: md::VideoMotionEstimatorOutput {
                motion_vector_heap: vector_heap,
            },
            input: md::VideoMotionEstimatorInput {
                input_texture,
                input_subresource: input_ref.InputSubresourceIndex,
                reference_texture,
                reference_subresource: input_ref.ReferenceSubresourceIndex,
                hint_heap,
            },
        })
    });
}

fn option_raw_heap(option: &ManuallyDrop<Option<ID3D12VideoMotionVectorHeap>>) -> *mut c_void {
    let value: &Option<ID3D12VideoMotionVectorHeap> = option;
    value
        .as_ref()
        .map_or(std::ptr::null_mut(), Interface::as_raw)
}

unsafe extern "system" fn video_encode_resolve_motion_vector_heap(
    this: *mut c_void,
    output: *const D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_OUTPUT,
    input: *const D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_INPUT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if output.is_null() || input.is_null() {
        abort_capture("Direct3D 12 ResolveMotionVectorHeap received a null argument");
    }
    let output_ref = unsafe { &*output };
    let input_ref = unsafe { &*input };
    let (texture, texture_inner) =
        unsafe { resolve_optional_resource_pair(option_raw(&output_ref.pMotionVectorTexture2D)) };
    let (heap, heap_inner) = unsafe {
        resolve_optional_kind(
            option_raw_motion_heap(&input_ref.pMotionVectorHeap),
            Kind::VideoMotionVectorHeap,
            "ResolveMotionVectorHeap heap",
        )
    };
    let coordinate = output_ref.MotionVectorCoordinate;
    let native_input = D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_INPUT {
        pMotionVectorHeap: motion_vector_heap_manually(heap_inner),
        PixelWidth: input_ref.PixelWidth,
        PixelHeight: input_ref.PixelHeight,
    };
    let native_output = D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_OUTPUT {
        pMotionVectorTexture2D: resource_manually(texture_inner),
        MotionVectorCoordinate: coordinate,
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_OUTPUT,
        *const D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_INPUT,
    ) = unsafe {
        video_slot(
            wrapper.inner,
            video_abi::VIDEO_ENCODE_RESOLVE_MOTION_VECTOR_HEAP,
        )
    };
    unsafe { call(wrapper.inner, &native_output, &native_input) };
    record_command(wrapper, |_| {
        Ok(md::Command::VideoResolveMotionVectorHeap {
            output: md::VideoResolveMotionVectorHeapOutput {
                motion_vector_texture: texture,
                coordinate: md::VideoResourceCoordinate {
                    x: coordinate.X,
                    y: coordinate.Y,
                    z: coordinate.Z,
                    subresource: coordinate.SubresourceIndex,
                },
            },
            input: md::VideoResolveMotionVectorHeapInput {
                motion_vector_heap: heap,
                pixel_width: input_ref.PixelWidth,
                pixel_height: input_ref.PixelHeight,
            },
        })
    });
}

fn option_raw_motion_heap(
    option: &ManuallyDrop<Option<ID3D12VideoMotionVectorHeap>>,
) -> *mut c_void {
    let value: &Option<ID3D12VideoMotionVectorHeap> = option;
    value
        .as_ref()
        .map_or(std::ptr::null_mut(), Interface::as_raw)
}
