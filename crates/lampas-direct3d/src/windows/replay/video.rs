use super::*;
use crate::windows::video as video_abi;
use crate::windows::video_encode as encode_abi;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HRESULT, IUnknown};

#[derive(Default)]
pub(super) struct VideoState {
    decoders: BTreeMap<ObjectId, IUnknown>,
    decoder_heaps: BTreeMap<ObjectId, IUnknown>,
    processors: BTreeMap<ObjectId, IUnknown>,
    motion_estimators: BTreeMap<ObjectId, IUnknown>,
    motion_vector_heaps: BTreeMap<ObjectId, IUnknown>,
    pub(super) encoders: BTreeMap<ObjectId, IUnknown>,
    encoder_heaps: BTreeMap<ObjectId, IUnknown>,
    pub(super) extension_commands: BTreeMap<ObjectId, IUnknown>,
    pub(super) encoder_codecs: BTreeMap<ObjectId, i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListKind {
    Decode,
    Process,
    Encode,
}

pub(super) struct VideoList {
    kind: ListKind,
    object: IUnknown,
}

impl VideoList {
    pub(super) fn create(
        device: &ID3D12Device,
        list_type: D3D12_COMMAND_LIST_TYPE,
        allocator: *mut c_void,
    ) -> Result<Self, Error> {
        let kind = list_kind(list_type).ok_or_else(|| {
            Error::Windows("Direct3D 12 video command list type is not a video type".to_owned())
        })?;
        let iid = match kind {
            ListKind::Decode => ID3D12VideoDecodeCommandList::IID,
            ListKind::Process => ID3D12VideoProcessCommandList::IID,
            ListKind::Encode => ID3D12VideoEncodeCommandList::IID,
        };
        let raw_device = Interface::as_raw(device);
        let vtable = super::device_vtable(device);
        let mut raw: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            (vtable.CreateCommandList)(
                raw_device,
                0,
                list_type,
                allocator,
                std::ptr::null_mut(),
                &iid,
                &mut raw,
            )
        };
        if result.0 < 0 || raw.is_null() {
            return Err(Error::Windows(format!(
                "Direct3D 12 CreateCommandList for video list failed: 0x{:08x}",
                result.0
            )));
        }
        Ok(Self {
            kind,
            object: unsafe { IUnknown::from_raw(raw) },
        })
    }

    pub(super) fn raw(&self) -> *mut c_void {
        Interface::as_raw(&self.object)
    }

    pub(super) fn close(&self) -> Result<(), Error> {
        let call: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            unsafe { video_slot(self.raw(), video_abi::VIDEO_LIST_CLOSE) };
        let result = unsafe { call(self.raw()) };
        if result.0 < 0 {
            return Err(Error::Windows(format!(
                "Direct3D 12 video command list Close failed: 0x{:08x}",
                result.0
            )));
        }
        Ok(())
    }
}

pub(super) fn list_kind(list_type: D3D12_COMMAND_LIST_TYPE) -> Option<ListKind> {
    match list_type {
        windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_VIDEO_DECODE => {
            Some(ListKind::Decode)
        }
        windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_VIDEO_PROCESS => {
            Some(ListKind::Process)
        }
        windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE => {
            Some(ListKind::Encode)
        }
        _ => None,
    }
}

unsafe fn video_slot<F>(raw: *mut c_void, slot: usize) -> F {
    let value = unsafe { video_abi::slot_function(raw, slot) };
    unsafe { std::mem::transmute_copy::<usize, F>(&value) }
}

fn list_slot(kind: ListKind, common: usize, encode: usize) -> usize {
    if kind == ListKind::Encode {
        encode
    } else {
        common
    }
}

fn barrier_slots(kind: ListKind) -> (usize, usize) {
    match kind {
        ListKind::Decode => (
            video_abi::VIDEO_DECODE_WAIT_BARRIER,
            video_abi::VIDEO_DECODE_SIGNAL_BARRIER,
        ),
        ListKind::Process => (
            video_abi::VIDEO_PROCESS_WAIT_BARRIER,
            video_abi::VIDEO_PROCESS_SIGNAL_BARRIER,
        ),
        ListKind::Encode => (
            video_abi::VIDEO_ENCODE_WAIT_BARRIER,
            video_abi::VIDEO_ENCODE_SIGNAL_BARRIER,
        ),
    }
}

struct TempInterface(*mut c_void);

impl Drop for TempInterface {
    fn drop(&mut self) {
        unsafe { agility::release(self.0) };
    }
}

fn with_video_device<T>(
    device: &ID3D12Device,
    iid: &GUID,
    body: impl FnOnce(*mut c_void) -> Result<T, Error>,
) -> Result<T, Error> {
    let raw =
        unsafe { agility::query_interface(Interface::as_raw(device), iid) }.ok_or_else(|| {
            Error::Windows(format!(
                "replay device does not expose the required Direct3D 12 video interface {iid:?}"
            ))
        })?;
    let guard = TempInterface(raw);
    body(guard.0)
}

fn session_raw(state: &ReplayState, session: Option<ObjectId>) -> Result<*mut c_void, Error> {
    match session {
        Some(id) => state
            .protected_sessions
            .get(&id)
            .map(Interface::as_raw)
            .ok_or(Error::MissingObject {
                kind: "protected session",
                id: id.raw(),
            }),
        None => Ok(std::ptr::null_mut()),
    }
}

pub(super) fn create_objects(state: &mut ReplayState, capture: &Capture) -> Result<(), Error> {
    for (&id, model) in &capture.video_objects {
        match model {
            md::VideoObject::Decoder {
                desc,
                protected_session,
            } => {
                let session = session_raw(state, *protected_session)?;
                let windows_desc = video_abi::decoder_desc_to_windows(desc);
                let raw = if protected_session.is_some() {
                    with_video_device(&state.device, &ID3D12VideoDevice2::IID, |device| {
                        let call: unsafe extern "system" fn(
                            *mut c_void,
                            *const D3D12_VIDEO_DECODER_DESC,
                            *mut c_void,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = unsafe {
                            video_slot(
                                device,
                                std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, CreateVideoDecoder1)
                                    / 8,
                            )
                        };
                        let mut output: *mut c_void = std::ptr::null_mut();
                        let result = unsafe {
                            call(
                                device,
                                &windows_desc,
                                session,
                                &ID3D12VideoDecoder1::IID,
                                &mut output,
                            )
                        };
                        if result.0 < 0 || output.is_null() {
                            return Err(Error::Windows(format!(
                                "CreateVideoDecoder1 failed: 0x{:08x}",
                                result.0
                            )));
                        }
                        Ok(output)
                    })?
                } else {
                    with_video_device(&state.device, &ID3D12VideoDevice::IID, |device| {
                        let call: unsafe extern "system" fn(
                            *mut c_void,
                            *const D3D12_VIDEO_DECODER_DESC,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = unsafe {
                            video_slot(
                                device,
                                std::mem::offset_of!(ID3D12VideoDevice_Vtbl, CreateVideoDecoder)
                                    / 8,
                            )
                        };
                        let mut output: *mut c_void = std::ptr::null_mut();
                        let result = unsafe {
                            call(device, &windows_desc, &ID3D12VideoDecoder::IID, &mut output)
                        };
                        if result.0 < 0 || output.is_null() {
                            return Err(Error::Windows(format!(
                                "CreateVideoDecoder failed: 0x{:08x}",
                                result.0
                            )));
                        }
                        Ok(output)
                    })?
                };
                state
                    .video
                    .decoders
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
            }
            md::VideoObject::DecoderHeap {
                desc,
                protected_session,
            } => {
                let session = session_raw(state, *protected_session)?;
                let windows_desc = video_abi::decoder_heap_desc_to_windows(desc);
                let raw = if protected_session.is_some() {
                    with_video_device(&state.device, &ID3D12VideoDevice2::IID, |device| {
                        let call: unsafe extern "system" fn(
                            *mut c_void,
                            *const D3D12_VIDEO_DECODER_HEAP_DESC,
                            *mut c_void,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = unsafe {
                            video_slot(
                                device,
                                std::mem::offset_of!(
                                    ID3D12VideoDevice2_Vtbl,
                                    CreateVideoDecoderHeap1
                                ) / 8,
                            )
                        };
                        let mut output: *mut c_void = std::ptr::null_mut();
                        let result = unsafe {
                            call(
                                device,
                                &windows_desc,
                                session,
                                &ID3D12VideoDecoderHeap1::IID,
                                &mut output,
                            )
                        };
                        if result.0 < 0 || output.is_null() {
                            return Err(Error::Windows(format!(
                                "CreateVideoDecoderHeap1 failed: 0x{:08x}",
                                result.0
                            )));
                        }
                        Ok(output)
                    })?
                } else {
                    with_video_device(&state.device, &ID3D12VideoDevice::IID, |device| {
                        let call: unsafe extern "system" fn(
                            *mut c_void,
                            *const D3D12_VIDEO_DECODER_HEAP_DESC,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = unsafe {
                            video_slot(
                                device,
                                std::mem::offset_of!(
                                    ID3D12VideoDevice_Vtbl,
                                    CreateVideoDecoderHeap
                                ) / 8,
                            )
                        };
                        let mut output: *mut c_void = std::ptr::null_mut();
                        let result = unsafe {
                            call(
                                device,
                                &windows_desc,
                                &ID3D12VideoDecoderHeap::IID,
                                &mut output,
                            )
                        };
                        if result.0 < 0 || output.is_null() {
                            return Err(Error::Windows(format!(
                                "CreateVideoDecoderHeap failed: 0x{:08x}",
                                result.0
                            )));
                        }
                        Ok(output)
                    })?
                };
                state
                    .video
                    .decoder_heaps
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
            }
            md::VideoObject::Processor {
                node_mask,
                protected_session,
                output,
                inputs,
                lut,
            } => {
                let session = session_raw(state, *protected_session)?;
                let windows_output = video_abi::process_output_desc_to_windows(output);
                let raw = if *lut {
                    let windows_inputs: Vec<video_abi::ProcessInputStreamDesc1> = inputs
                        .iter()
                        .map(video_abi::process_input_desc1_to_windows)
                        .collect();
                    with_video_device(&state.device, &video_abi::IID_VIDEO_DEVICE5, |device| {
                        let call: unsafe extern "system" fn(
                            *mut c_void,
                            u32,
                            *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
                            u32,
                            *const video_abi::ProcessInputStreamDesc1,
                            *mut c_void,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = unsafe {
                            video_slot(device, video_abi::VIDEO_DEVICE5_CREATE_PROCESSOR2)
                        };
                        let mut output_ptr: *mut c_void = std::ptr::null_mut();
                        let result = unsafe {
                            call(
                                device,
                                *node_mask,
                                &windows_output,
                                windows_inputs.len() as u32,
                                if windows_inputs.is_empty() {
                                    std::ptr::null()
                                } else {
                                    windows_inputs.as_ptr()
                                },
                                session,
                                &video_abi::IID_VIDEO_PROCESSOR2,
                                &mut output_ptr,
                            )
                        };
                        if result.0 < 0 || output_ptr.is_null() {
                            return Err(Error::Windows(format!(
                                "CreateVideoProcessor2 failed: 0x{:08x}",
                                result.0
                            )));
                        }
                        Ok(output_ptr)
                    })?
                } else {
                    let windows_inputs: Vec<D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC> = inputs
                        .iter()
                        .map(video_abi::process_input_desc_to_windows)
                        .collect();
                    if protected_session.is_some() {
                        with_video_device(&state.device, &ID3D12VideoDevice2::IID, |device| {
                            let call: unsafe extern "system" fn(
                                *mut c_void,
                                u32,
                                *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
                                u32,
                                *const D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
                                *mut c_void,
                                *const GUID,
                                *mut *mut c_void,
                            )
                                -> HRESULT = unsafe {
                                video_slot(
                                    device,
                                    std::mem::offset_of!(
                                        ID3D12VideoDevice2_Vtbl,
                                        CreateVideoProcessor1
                                    ) / 8,
                                )
                            };
                            let mut output_ptr: *mut c_void = std::ptr::null_mut();
                            let result = unsafe {
                                call(
                                    device,
                                    *node_mask,
                                    &windows_output,
                                    windows_inputs.len() as u32,
                                    if windows_inputs.is_empty() {
                                        std::ptr::null()
                                    } else {
                                        windows_inputs.as_ptr()
                                    },
                                    session,
                                    &ID3D12VideoProcessor1::IID,
                                    &mut output_ptr,
                                )
                            };
                            if result.0 < 0 || output_ptr.is_null() {
                                return Err(Error::Windows(format!(
                                    "CreateVideoProcessor1 failed: 0x{:08x}",
                                    result.0
                                )));
                            }
                            Ok(output_ptr)
                        })?
                    } else {
                        with_video_device(&state.device, &ID3D12VideoDevice::IID, |device| {
                            let call: unsafe extern "system" fn(
                                *mut c_void,
                                u32,
                                *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_DESC,
                                u32,
                                *const D3D12_VIDEO_PROCESS_INPUT_STREAM_DESC,
                                *const GUID,
                                *mut *mut c_void,
                            )
                                -> HRESULT = unsafe {
                                video_slot(
                                    device,
                                    std::mem::offset_of!(
                                        ID3D12VideoDevice_Vtbl,
                                        CreateVideoProcessor
                                    ) / 8,
                                )
                            };
                            let mut output_ptr: *mut c_void = std::ptr::null_mut();
                            let result = unsafe {
                                call(
                                    device,
                                    *node_mask,
                                    &windows_output,
                                    windows_inputs.len() as u32,
                                    if windows_inputs.is_empty() {
                                        std::ptr::null()
                                    } else {
                                        windows_inputs.as_ptr()
                                    },
                                    &ID3D12VideoProcessor::IID,
                                    &mut output_ptr,
                                )
                            };
                            if result.0 < 0 || output_ptr.is_null() {
                                return Err(Error::Windows(format!(
                                    "CreateVideoProcessor failed: 0x{:08x}",
                                    result.0
                                )));
                            }
                            Ok(output_ptr)
                        })?
                    }
                };
                state
                    .video
                    .processors
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
            }
            md::VideoObject::MotionEstimator {
                desc,
                protected_session,
            } => {
                let session = session_raw(state, *protected_session)?;
                let (windows_desc, _) = video_abi::motion_descs_to_windows(desc);
                let raw = with_video_device(&state.device, &ID3D12VideoDevice1::IID, |device| {
                    let call: unsafe extern "system" fn(
                        *mut c_void,
                        *const D3D12_VIDEO_MOTION_ESTIMATOR_DESC,
                        *mut c_void,
                        *const GUID,
                        *mut *mut c_void,
                    ) -> HRESULT = unsafe {
                        video_slot(
                            device,
                            std::mem::offset_of!(
                                ID3D12VideoDevice1_Vtbl,
                                CreateVideoMotionEstimator
                            ) / 8,
                        )
                    };
                    let mut output: *mut c_void = std::ptr::null_mut();
                    let result = unsafe {
                        call(
                            device,
                            &windows_desc,
                            session,
                            &ID3D12VideoMotionEstimator::IID,
                            &mut output,
                        )
                    };
                    if result.0 < 0 || output.is_null() {
                        return Err(Error::Windows(format!(
                            "CreateVideoMotionEstimator failed: 0x{:08x}",
                            result.0
                        )));
                    }
                    Ok(output)
                })?;
                state
                    .video
                    .motion_estimators
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
            }
            md::VideoObject::MotionVectorHeap {
                desc,
                protected_session,
            } => {
                let session = session_raw(state, *protected_session)?;
                let (_, windows_desc) = video_abi::motion_descs_to_windows(desc);
                let raw = with_video_device(&state.device, &ID3D12VideoDevice1::IID, |device| {
                    let call: unsafe extern "system" fn(
                        *mut c_void,
                        *const D3D12_VIDEO_MOTION_VECTOR_HEAP_DESC,
                        *mut c_void,
                        *const GUID,
                        *mut *mut c_void,
                    ) -> HRESULT = unsafe {
                        video_slot(
                            device,
                            std::mem::offset_of!(
                                ID3D12VideoDevice1_Vtbl,
                                CreateVideoMotionVectorHeap
                            ) / 8,
                        )
                    };
                    let mut output: *mut c_void = std::ptr::null_mut();
                    let result = unsafe {
                        call(
                            device,
                            &windows_desc,
                            session,
                            &ID3D12VideoMotionVectorHeap::IID,
                            &mut output,
                        )
                    };
                    if result.0 < 0 || output.is_null() {
                        return Err(Error::Windows(format!(
                            "CreateVideoMotionVectorHeap failed: 0x{:08x}",
                            result.0
                        )));
                    }
                    Ok(output)
                })?;
                state
                    .video
                    .motion_vector_heaps
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
            }
            md::VideoObject::Encoder {
                desc,
                protected_session,
            } => {
                if protected_session.is_some() {
                    return Err(Error::Windows(
                        "Direct3D 12 video encoder creation does not take a protected session"
                            .to_owned(),
                    ));
                }
                let built = encode_abi::encoder_desc_to_windows(desc).map_err(Error::Windows)?;
                let raw = with_video_device(&state.device, &ID3D12VideoDevice3::IID, |device| {
                    let call: unsafe extern "system" fn(
                        *mut c_void,
                        *const D3D12_VIDEO_ENCODER_DESC,
                        *const GUID,
                        *mut *mut c_void,
                    ) -> HRESULT = unsafe {
                        video_slot(
                            device,
                            std::mem::offset_of!(ID3D12VideoDevice3_Vtbl, CreateVideoEncoder) / 8,
                        )
                    };
                    let mut output: *mut c_void = std::ptr::null_mut();
                    let result = unsafe {
                        call(device, built.desc(), &ID3D12VideoEncoder::IID, &mut output)
                    };
                    if result.0 < 0 || output.is_null() {
                        return Err(Error::Windows(format!(
                            "CreateVideoEncoder failed: 0x{:08x}",
                            result.0
                        )));
                    }
                    Ok(output)
                })?;
                state
                    .video
                    .encoders
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
                state.video.encoder_codecs.insert(id, desc.codec);
            }
            md::VideoObject::EncoderHeap {
                desc,
                protected_session,
            } => {
                if protected_session.is_some() {
                    return Err(Error::Windows(
                        "Direct3D 12 video encoder heap creation does not take a protected session"
                            .to_owned(),
                    ));
                }
                let built =
                    encode_abi::encoder_heap_desc_to_windows(desc).map_err(Error::Windows)?;
                let raw = if desc.pow2_downscale_factor.is_some() {
                    with_video_device(&state.device, &encode_abi::IID_VIDEO_DEVICE4, |device| {
                        let call: unsafe extern "system" fn(
                            *mut c_void,
                            *const encode_abi::EncoderHeapDesc1,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = unsafe {
                            video_slot(device, video_abi::VIDEO_DEVICE4_CREATE_ENCODER_HEAP1)
                        };
                        let mut output: *mut c_void = std::ptr::null_mut();
                        let result = unsafe {
                            call(
                                device,
                                built.desc1(),
                                &encode_abi::IID_VIDEO_ENCODER_HEAP1,
                                &mut output,
                            )
                        };
                        if result.0 < 0 || output.is_null() {
                            return Err(Error::Windows(format!(
                                "CreateVideoEncoderHeap1 failed: 0x{:08x}",
                                result.0
                            )));
                        }
                        Ok(output)
                    })?
                } else {
                    with_video_device(&state.device, &ID3D12VideoDevice3::IID, |device| {
                        let call: unsafe extern "system" fn(
                            *mut c_void,
                            *const D3D12_VIDEO_ENCODER_HEAP_DESC,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = unsafe {
                            video_slot(
                                device,
                                std::mem::offset_of!(
                                    ID3D12VideoDevice3_Vtbl,
                                    CreateVideoEncoderHeap
                                ) / 8,
                            )
                        };
                        let mut output: *mut c_void = std::ptr::null_mut();
                        let result = unsafe {
                            call(
                                device,
                                built.base(),
                                &ID3D12VideoEncoderHeap::IID,
                                &mut output,
                            )
                        };
                        if result.0 < 0 || output.is_null() {
                            return Err(Error::Windows(format!(
                                "CreateVideoEncoderHeap failed: 0x{:08x}",
                                result.0
                            )));
                        }
                        Ok(output)
                    })?
                };
                state
                    .video
                    .encoder_heaps
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
            }
            md::VideoObject::ExtensionCommand {
                desc,
                parameters,
                protected_session,
            } => {
                let session = session_raw(state, *protected_session)?;
                let windows_desc = encode_abi::extension_desc_to_windows(desc);
                let creation = patch_parameters(state, parameters)?;
                let raw = with_video_device(&state.device, &ID3D12VideoDevice2::IID, |device| {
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
                            device,
                            std::mem::offset_of!(
                                ID3D12VideoDevice2_Vtbl,
                                CreateVideoExtensionCommand
                            ) / 8,
                        )
                    };
                    let mut output: *mut c_void = std::ptr::null_mut();
                    let result = unsafe {
                        call(
                            device,
                            &windows_desc,
                            if creation.is_empty() {
                                std::ptr::null()
                            } else {
                                creation.as_ptr().cast()
                            },
                            creation.len(),
                            session,
                            &ID3D12VideoExtensionCommand::IID,
                            &mut output,
                        )
                    };
                    if result.0 < 0 || output.is_null() {
                        return Err(Error::Windows(format!(
                            "CreateVideoExtensionCommand failed: 0x{:08x}",
                            result.0
                        )));
                    }
                    Ok(output)
                })?;
                state
                    .video
                    .extension_commands
                    .insert(id, unsafe { IUnknown::from_raw(raw) });
            }
        }
    }
    Ok(())
}

fn missing_video(kind: &'static str, id: ObjectId) -> Error {
    Error::MissingObject { kind, id: id.raw() }
}

fn video_raw(
    map: &BTreeMap<ObjectId, IUnknown>,
    id: Option<ObjectId>,
    kind: &'static str,
) -> Result<*mut c_void, Error> {
    match id {
        Some(id) => map
            .get(&id)
            .map(Interface::as_raw)
            .ok_or_else(|| missing_video(kind, id)),
        None => Ok(std::ptr::null_mut()),
    }
}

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

fn optional_resource_raw(state: &ReplayState, id: Option<ObjectId>) -> Result<*mut c_void, Error> {
    match id {
        Some(id) => state.resource_raw(id),
        None => Ok(std::ptr::null_mut()),
    }
}

unsafe fn build_decode_input(
    state: &ReplayState,
    input: &md::VideoDecodeInputArguments,
    buffers: &mut NativeBuffers,
) -> Result<D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS, Error> {
    if input.frame_arguments.len() > 10 {
        return Err(Error::Windows(format!(
            "Direct3D 12 replay decode has {} frame arguments, expected at most 10",
            input.frame_arguments.len()
        )));
    }
    let mut arguments = [D3D12_VIDEO_DECODE_FRAME_ARGUMENT::default(); 10];
    for (index, argument) in input.frame_arguments.iter().enumerate() {
        let (pointer, size) = buffers.blob(argument.data.clone());
        arguments[index] = D3D12_VIDEO_DECODE_FRAME_ARGUMENT {
            Type: D3D12_VIDEO_DECODE_ARGUMENT_TYPE(argument.argument_type),
            Size: size,
            pData: pointer,
        };
    }
    let mut textures = Vec::with_capacity(input.reference_frames.len());
    let mut subresources = Vec::with_capacity(input.reference_frames.len());
    for frame in &input.reference_frames {
        textures.push(optional_resource_raw(state, frame.texture)?);
        subresources.push(frame.subresource);
    }
    let heap_pointers = match &input.reference_heaps {
        Some(heaps) => {
            if heaps.len() != input.reference_frames.len() {
                return Err(Error::Windows(
                    "Direct3D 12 replay decode reference heap count does not match reference frame count"
                        .to_owned(),
                ));
            }
            let mut pointers = Vec::with_capacity(heaps.len());
            for heap in heaps {
                pointers.push(video_raw(
                    &state.video.decoder_heaps,
                    *heap,
                    "video decoder heap",
                )?);
            }
            Some(pointers)
        }
        None => None,
    };
    let texture_count = input.reference_frames.len() as u32;
    let texture_pointer = buffers.pointer_array(textures);
    let subresource_pointer = buffers.u32_array(subresources);
    let heap_pointer = match heap_pointers {
        Some(pointers) => buffers.pointer_array(pointers).cast(),
        None => std::ptr::null_mut(),
    };
    let bitstream = optional_resource_raw(state, input.compressed_bitstream.buffer)?;
    let heap = video_raw(&state.video.decoder_heaps, input.heap, "video decoder heap")?;
    let native = D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS {
        NumFrameArguments: input.frame_arguments.len() as u32,
        FrameArguments: arguments,
        ReferenceFrames: D3D12_VIDEO_DECODE_REFERENCE_FRAMES {
            NumTexture2Ds: texture_count,
            ppTexture2Ds: texture_pointer.cast(),
            pSubresources: subresource_pointer,
            ppHeaps: heap_pointer,
        },
        CompressedBitstream: D3D12_VIDEO_DECODE_COMPRESSED_BITSTREAM {
            pBuffer: resource_manually(bitstream),
            Offset: input.compressed_bitstream.offset,
            Size: input.compressed_bitstream.size,
        },
        pHeap: decoder_heap_manually(heap),
    };
    Ok(native)
}

unsafe fn call_decode_frame(
    state: &ReplayState,
    list: &VideoList,
    command: &md::Command,
) -> Result<(), Error> {
    let md::Command::VideoDecodeFrame {
        decoder,
        output,
        input,
    } = command
    else {
        unreachable!("decode frame dispatch checked command");
    };
    let decoder = state
        .video
        .decoders
        .get(decoder)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video decoder", *decoder))?;
    let mut buffers = NativeBuffers::default();
    let native_input = unsafe { build_decode_input(state, input, &mut buffers)? };
    let output_texture = optional_resource_raw(state, output.texture)?;
    let reference_texture = optional_resource_raw(state, output.conversion.reference_texture)?;
    if let Some(histograms) = &output.histograms {
        let mut native_histograms: [D3D12_VIDEO_DECODE_OUTPUT_HISTOGRAM; 4] =
            std::array::from_fn(|_| D3D12_VIDEO_DECODE_OUTPUT_HISTOGRAM::default());
        for (index, slot) in native_histograms.iter_mut().enumerate() {
            let histogram = histograms
                .get(index)
                .copied()
                .unwrap_or(md::VideoDecodeHistogram {
                    offset: 0,
                    buffer: None,
                });
            *slot = D3D12_VIDEO_DECODE_OUTPUT_HISTOGRAM {
                Offset: histogram.offset,
                pBuffer: resource_manually(optional_resource_raw(state, histogram.buffer)?),
            };
        }
        let native_output = D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS1 {
            pOutputTexture2D: resource_manually(output_texture),
            OutputSubresource: output.subresource,
            ConversionArguments: D3D12_VIDEO_DECODE_CONVERSION_ARGUMENTS1 {
                Enable: windows::core::BOOL::from(output.conversion.enable),
                pReferenceTexture2D: resource_manually(reference_texture),
                ReferenceSubresource: output.conversion.reference_subresource,
                OutputColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
                    output.conversion.output_color_space,
                ),
                DecodeColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
                    output.conversion.decode_color_space,
                ),
                OutputWidth: output.conversion.output_width,
                OutputHeight: output.conversion.output_height,
            },
            Histograms: native_histograms,
        };
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS1,
            *const D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
        ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_DECODE_FRAME1) };
        unsafe { call(list.raw(), decoder, &native_output, &native_input) };
    } else {
        let native_output = D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS {
            pOutputTexture2D: resource_manually(output_texture),
            OutputSubresource: output.subresource,
            ConversionArguments: D3D12_VIDEO_DECODE_CONVERSION_ARGUMENTS {
                Enable: windows::core::BOOL::from(output.conversion.enable),
                pReferenceTexture2D: resource_manually(reference_texture),
                ReferenceSubresource: output.conversion.reference_subresource,
                OutputColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
                    output.conversion.output_color_space,
                ),
                DecodeColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(
                    output.conversion.decode_color_space,
                ),
            },
        };
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS,
            *const D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS,
        ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_DECODE_FRAME) };
        unsafe { call(list.raw(), decoder, &native_output, &native_input) };
    }
    drop(buffers);
    Ok(())
}

struct ProcessBuffers {
    buffers: NativeBuffers,
    streams: [D3D12_VIDEO_PROCESS_INPUT_STREAM; 2],
}

unsafe fn build_process_streams(
    state: &ReplayState,
    input: &md::VideoProcessInputArguments,
) -> Result<ProcessBuffers, Error> {
    let mut buffers = NativeBuffers::default();
    let mut streams = [
        D3D12_VIDEO_PROCESS_INPUT_STREAM::default(),
        D3D12_VIDEO_PROCESS_INPUT_STREAM::default(),
    ];
    for index in 0..2 {
        let source = &input.streams[index];
        let texture = optional_resource_raw(state, source.texture)?;
        let mut past = Vec::with_capacity(source.past_frames.len());
        let mut past_subresources = Vec::with_capacity(source.past_frames.len());
        for frame in &source.past_frames {
            past.push(optional_resource_raw(state, frame.texture)?);
            past_subresources.push(frame.subresource);
        }
        let mut future = Vec::with_capacity(source.future_frames.len());
        let mut future_subresources = Vec::with_capacity(source.future_frames.len());
        for frame in &source.future_frames {
            future.push(optional_resource_raw(state, frame.texture)?);
            future_subresources.push(frame.subresource);
        }
        let stream = D3D12_VIDEO_PROCESS_INPUT_STREAM {
            pTexture2D: resource_manually(texture),
            Subresource: source.subresource,
            ReferenceSet: D3D12_VIDEO_PROCESS_REFERENCE_SET {
                NumPastFrames: past.len() as u32,
                ppPastFrames: buffers.pointer_array(past).cast(),
                pPastSubresources: buffers.u32_array(past_subresources),
                NumFutureFrames: future.len() as u32,
                ppFutureFrames: buffers.pointer_array(future).cast(),
                pFutureSubresources: buffers.u32_array(future_subresources),
            },
        };
        streams[index] = stream;
    }
    Ok(ProcessBuffers { buffers, streams })
}

unsafe fn build_process_lut(
    state: &ReplayState,
    lut: &md::VideoLutTransform,
) -> Result<video_abi::ProcessTransformLut, Error> {
    Ok(video_abi::ProcessTransformLut {
        configuration: video_abi::lut_configuration_to_windows(&lut.configuration),
        update_flags: lut.update_flags,
        csc_matrix: lut.csc_matrix,
        transform_1dlut: optional_resource_raw(state, lut.transform_1dlut)?,
        subresource_1dlut: lut.subresource_1dlut,
        input_spacing_1dlut: optional_resource_raw(state, lut.input_spacing_1dlut)?,
        subresource_input_spacing_1dlut: lut.subresource_input_spacing_1dlut,
        transform_3dlut: optional_resource_raw(state, lut.transform_3dlut)?,
    })
}

unsafe fn call_process_frames(
    state: &ReplayState,
    list: &VideoList,
    command: &md::Command,
) -> Result<(), Error> {
    let md::Command::VideoProcessFrames {
        processor,
        output,
        inputs,
    } = command
    else {
        unreachable!("process frames dispatch checked command");
    };
    let processor = state
        .video
        .processors
        .get(processor)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video processor", *processor))?;
    let mut native_output = D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS::default();
    for index in 0..2 {
        let stream = output.streams[index];
        native_output.OutputStream[index].pTexture2D =
            resource_manually(optional_resource_raw(state, stream.texture)?);
        native_output.OutputStream[index].Subresource = stream.subresource;
    }
    native_output.TargetRectangle = video_abi::rect_to_windows(output.target_rectangle);
    let use_lut = inputs.iter().any(|input| input.lut.is_some());
    let use_field = inputs.iter().any(|input| input.field_type != 0);
    if use_lut {
        let mut storages = Vec::with_capacity(inputs.len());
        for input in inputs {
            let streams = unsafe { build_process_streams(state, input)? };
            let lut_mode = unsafe {
                build_process_lut(state, input.lut.as_ref().expect("lut mode checked present"))?
            };
            let base = D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1 {
                InputStream: streams.streams,
                Transform: video_abi::transform_to_windows(&input.transform),
                Flags: video_abi::flags_from_u32(input.flags),
                RateInfo: video_abi::input_rate_to_windows(&input.rate),
                FilterLevels: input.filter_levels,
                AlphaBlending: video_abi::alpha_blending_to_windows(&input.alpha_blending),
                FieldType: D3D12_VIDEO_FIELD_TYPE(input.field_type),
            };
            storages.push((
                streams.buffers,
                video_abi::ProcessInputArguments2 { base, lut_mode },
            ));
        }
        let native_inputs: Vec<video_abi::ProcessInputArguments2> = storages
            .iter()
            .map(|(_, arguments)| video_abi::ProcessInputArguments2 {
                base: D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1 {
                    InputStream: [
                        clone_process_stream(&arguments.base.InputStream[0]),
                        clone_process_stream(&arguments.base.InputStream[1]),
                    ],
                    Transform: arguments.base.Transform,
                    Flags: arguments.base.Flags,
                    RateInfo: arguments.base.RateInfo,
                    FilterLevels: arguments.base.FilterLevels,
                    AlphaBlending: arguments.base.AlphaBlending,
                    FieldType: arguments.base.FieldType,
                },
                lut_mode: arguments.lut_mode,
            })
            .collect();
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
            u32,
            *const video_abi::ProcessInputArguments2,
        ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_PROCESS_FRAMES2) };
        unsafe {
            call(
                list.raw(),
                processor,
                &native_output,
                native_inputs.len() as u32,
                if native_inputs.is_empty() {
                    std::ptr::null()
                } else {
                    native_inputs.as_ptr()
                },
            )
        };
        drop(storages);
    } else if use_field {
        let mut adapters = Vec::with_capacity(inputs.len());
        for input in inputs {
            let streams = unsafe { build_process_streams(state, input)? };
            let arguments = D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1 {
                InputStream: streams.streams,
                Transform: video_abi::transform_to_windows(&input.transform),
                Flags: video_abi::flags_from_u32(input.flags),
                RateInfo: video_abi::input_rate_to_windows(&input.rate),
                FilterLevels: input.filter_levels,
                AlphaBlending: video_abi::alpha_blending_to_windows(&input.alpha_blending),
                FieldType: D3D12_VIDEO_FIELD_TYPE(input.field_type),
            };
            adapters.push((streams.buffers, arguments));
        }
        let native_inputs: Vec<D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1> = adapters
            .iter()
            .map(
                |(_, arguments)| D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1 {
                    InputStream: [
                        clone_process_stream(&arguments.InputStream[0]),
                        clone_process_stream(&arguments.InputStream[1]),
                    ],
                    Transform: arguments.Transform,
                    Flags: arguments.Flags,
                    RateInfo: arguments.RateInfo,
                    FilterLevels: arguments.FilterLevels,
                    AlphaBlending: arguments.AlphaBlending,
                    FieldType: arguments.FieldType,
                },
            )
            .collect();
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
            u32,
            *const D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS1,
        ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_PROCESS_FRAMES1) };
        unsafe {
            call(
                list.raw(),
                processor,
                &native_output,
                native_inputs.len() as u32,
                if native_inputs.is_empty() {
                    std::ptr::null()
                } else {
                    native_inputs.as_ptr()
                },
            )
        };
        drop(adapters);
    } else {
        let mut adapters = Vec::with_capacity(inputs.len());
        for input in inputs {
            let streams = unsafe { build_process_streams(state, input)? };
            let arguments = D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS {
                InputStream: streams.streams,
                Transform: video_abi::transform_to_windows(&input.transform),
                Flags: video_abi::flags_from_u32(input.flags),
                RateInfo: video_abi::input_rate_to_windows(&input.rate),
                FilterLevels: input.filter_levels,
                AlphaBlending: video_abi::alpha_blending_to_windows(&input.alpha_blending),
            };
            adapters.push((streams.buffers, arguments));
        }
        let native_inputs: Vec<D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS> = adapters
            .iter()
            .map(
                |(_, arguments)| D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS {
                    InputStream: [
                        clone_process_stream(&arguments.InputStream[0]),
                        clone_process_stream(&arguments.InputStream[1]),
                    ],
                    Transform: arguments.Transform,
                    Flags: arguments.Flags,
                    RateInfo: arguments.RateInfo,
                    FilterLevels: arguments.FilterLevels,
                    AlphaBlending: arguments.AlphaBlending,
                },
            )
            .collect();
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D12_VIDEO_PROCESS_OUTPUT_STREAM_ARGUMENTS,
            u32,
            *const D3D12_VIDEO_PROCESS_INPUT_STREAM_ARGUMENTS,
        ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_PROCESS_FRAMES) };
        unsafe {
            call(
                list.raw(),
                processor,
                &native_output,
                native_inputs.len() as u32,
                if native_inputs.is_empty() {
                    std::ptr::null()
                } else {
                    native_inputs.as_ptr()
                },
            )
        };
        drop(adapters);
    }
    Ok(())
}

fn clone_process_stream(
    source: &D3D12_VIDEO_PROCESS_INPUT_STREAM,
) -> D3D12_VIDEO_PROCESS_INPUT_STREAM {
    D3D12_VIDEO_PROCESS_INPUT_STREAM {
        pTexture2D: ManuallyDrop::new(unsafe {
            source
                .pTexture2D
                .as_ref()
                .map(|resource| ID3D12Resource::from_raw(Interface::as_raw(resource)))
        }),
        Subresource: source.Subresource,
        ReferenceSet: D3D12_VIDEO_PROCESS_REFERENCE_SET {
            NumPastFrames: source.ReferenceSet.NumPastFrames,
            ppPastFrames: source.ReferenceSet.ppPastFrames,
            pPastSubresources: source.ReferenceSet.pPastSubresources,
            NumFutureFrames: source.ReferenceSet.NumFutureFrames,
            ppFutureFrames: source.ReferenceSet.ppFutureFrames,
            pFutureSubresources: source.ReferenceSet.pFutureSubresources,
        },
    }
}

unsafe fn apply_video_transition(
    state: &mut ReplayState,
    list: &VideoList,
    resource: ObjectId,
    subresource: u32,
    after: u32,
    flags: u32,
) -> Result<(), Error> {
    let entry = state
        .resources
        .get_mut(&resource)
        .ok_or(Error::MissingResource {
            resource: resource.raw(),
        })?;
    let raw = Interface::as_raw(&entry.resource);
    let call: unsafe extern "system" fn(*mut c_void, u32, *const D3D12_RESOURCE_BARRIER) =
        unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_RESOURCE_BARRIER) };
    let count = entry.states.len();
    if subresource == u32::MAX {
        for index in 0..count {
            let before = entry.states[index];
            entry.layouts[index] = None;
            if before != after {
                let barrier = transition_barrier(raw, index as u32, before, after, flags);
                unsafe { call(list.raw(), 1, &barrier) };
                entry.states[index] = after;
            }
        }
    } else {
        let index = subresource as usize;
        if index >= count {
            return Err(Error::Windows(format!(
                "barrier subresource {index} exceeds resource {} subresource count {count}",
                resource.raw()
            )));
        }
        let before = entry.states[index];
        entry.layouts[index] = None;
        if before != after {
            let barrier = transition_barrier(raw, subresource, before, after, flags);
            unsafe { call(list.raw(), 1, &barrier) };
            entry.states[index] = after;
        }
    }
    Ok(())
}

unsafe fn apply_video_barrier(
    state: &mut ReplayState,
    list: &VideoList,
    barrier: &md::ResourceBarrier,
) -> Result<(), Error> {
    match barrier {
        md::ResourceBarrier::Transition {
            resource,
            subresource,
            after,
            flags,
            ..
        } => unsafe {
            apply_video_transition(state, list, *resource, *subresource, *after, *flags)
        },
        md::ResourceBarrier::Uav { resource } => {
            let raw = match resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let barrier = uav_barrier(raw);
            let call: unsafe extern "system" fn(*mut c_void, u32, *const D3D12_RESOURCE_BARRIER) =
                unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_RESOURCE_BARRIER) };
            unsafe { call(list.raw(), 1, &barrier) };
            Ok(())
        }
        md::ResourceBarrier::Aliasing { before, after } => {
            let before = match before {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let after = match after {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let barrier = aliasing_barrier(before, after);
            let call: unsafe extern "system" fn(*mut c_void, u32, *const D3D12_RESOURCE_BARRIER) =
                unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_RESOURCE_BARRIER) };
            unsafe { call(list.raw(), 1, &barrier) };
            Ok(())
        }
    }
}

unsafe fn apply_estimate_motion(
    state: &ReplayState,
    list: &VideoList,
    command: &md::Command,
) -> Result<(), Error> {
    let md::Command::VideoEstimateMotion {
        estimator,
        output,
        input,
    } = command
    else {
        unreachable!("estimate motion dispatch checked command");
    };
    if list.kind != ListKind::Encode {
        return Err(Error::Windows(
            "Direct3D 12 EstimateMotion replay reached a non-encode video command list".to_owned(),
        ));
    }
    let estimator = state
        .video
        .motion_estimators
        .get(estimator)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video motion estimator", *estimator))?;
    let native_input = D3D12_VIDEO_MOTION_ESTIMATOR_INPUT {
        pInputTexture2D: resource_manually(optional_resource_raw(state, input.input_texture)?),
        InputSubresourceIndex: input.input_subresource,
        pReferenceTexture2D: resource_manually(optional_resource_raw(
            state,
            input.reference_texture,
        )?),
        ReferenceSubresourceIndex: input.reference_subresource,
        pHintMotionVectorHeap: motion_vector_heap_manually(video_raw(
            &state.video.motion_vector_heaps,
            input.hint_heap,
            "video motion vector heap",
        )?),
    };
    let native_output = D3D12_VIDEO_MOTION_ESTIMATOR_OUTPUT {
        pMotionVectorHeap: motion_vector_heap_manually(video_raw(
            &state.video.motion_vector_heaps,
            output.motion_vector_heap,
            "video motion vector heap",
        )?),
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_MOTION_ESTIMATOR_OUTPUT,
        *const D3D12_VIDEO_MOTION_ESTIMATOR_INPUT,
    ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_ENCODE_ESTIMATE_MOTION) };
    unsafe { call(list.raw(), estimator, &native_output, &native_input) };
    Ok(())
}

unsafe fn apply_resolve_motion(
    state: &ReplayState,
    list: &VideoList,
    command: &md::Command,
) -> Result<(), Error> {
    let md::Command::VideoResolveMotionVectorHeap { output, input } = command else {
        unreachable!("resolve motion dispatch checked command");
    };
    if list.kind != ListKind::Encode {
        return Err(Error::Windows(
            "Direct3D 12 ResolveMotionVectorHeap replay reached a non-encode video command list"
                .to_owned(),
        ));
    }
    let native_input = D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_INPUT {
        pMotionVectorHeap: motion_vector_heap_manually(video_raw(
            &state.video.motion_vector_heaps,
            input.motion_vector_heap,
            "video motion vector heap",
        )?),
        PixelWidth: input.pixel_width,
        PixelHeight: input.pixel_height,
    };
    let native_output = D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_OUTPUT {
        pMotionVectorTexture2D: resource_manually(optional_resource_raw(
            state,
            output.motion_vector_texture,
        )?),
        MotionVectorCoordinate: D3D12_RESOURCE_COORDINATE {
            X: output.coordinate.x,
            Y: output.coordinate.y,
            Z: output.coordinate.z,
            SubresourceIndex: output.coordinate.subresource,
        },
    };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_OUTPUT,
        *const D3D12_RESOLVE_VIDEO_MOTION_VECTOR_HEAP_INPUT,
    ) = unsafe {
        video_slot(
            list.raw(),
            video_abi::VIDEO_ENCODE_RESOLVE_MOTION_VECTOR_HEAP,
        )
    };
    unsafe { call(list.raw(), &native_output, &native_input) };
    Ok(())
}

fn patch_parameters(
    state: &ReplayState,
    payload: &md::VideoParameterPayload,
) -> Result<Vec<u8>, Error> {
    let mut data = payload.data.clone();
    for reference in &payload.references {
        let offset = reference.offset as usize;
        let end = offset.checked_add(8).ok_or_else(|| {
            Error::Windows("Direct3D 12 video parameter reference offset overflow".to_owned())
        })?;
        if end > data.len() {
            return Err(Error::Windows(format!(
                "Direct3D 12 video parameter reference offset {offset} exceeds {} payload bytes",
                data.len()
            )));
        }
        let raw = state.resource_raw(reference.resource)? as u64;
        data[offset..end].copy_from_slice(&raw.to_le_bytes());
    }
    Ok(data)
}

fn resolve_resource_raw(state: &ReplayState, id: Option<ObjectId>) -> Result<*mut c_void, String> {
    match id {
        Some(id) => state
            .resources
            .get(&id)
            .map(|entry| Interface::as_raw(&entry.resource))
            .ok_or_else(|| format!("Direct3D 12 replay resource {} is missing", id.raw())),
        None => Ok(std::ptr::null_mut()),
    }
}

fn resolve_fence_raw(state: &ReplayState, id: Option<ObjectId>) -> Result<*mut c_void, String> {
    match id {
        Some(id) => state
            .fences
            .get(&id)
            .map(Interface::as_raw)
            .ok_or_else(|| format!("Direct3D 12 replay fence {} is missing", id.raw())),
        None => Ok(std::ptr::null_mut()),
    }
}

fn extension_command_slot(kind: ListKind, initialize: bool) -> usize {
    match (kind, initialize) {
        (ListKind::Encode, true) => video_abi::VIDEO_ENCODE_INITIALIZE_EXTENSION,
        (ListKind::Encode, false) => video_abi::VIDEO_ENCODE_EXECUTE_EXTENSION,
        (_, true) => video_abi::VIDEO_LIST_INITIALIZE_EXTENSION,
        (_, false) => video_abi::VIDEO_LIST_EXECUTE_EXTENSION,
    }
}

unsafe fn apply_extension_command(
    state: &ReplayState,
    list: &VideoList,
    extension_command: ObjectId,
    parameters: &md::VideoParameterPayload,
    initialize: bool,
) -> Result<(), Error> {
    let raw = state
        .video
        .extension_commands
        .get(&extension_command)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video extension command", extension_command))?;
    let patched = patch_parameters(state, parameters)?;
    let slot = extension_command_slot(list.kind, initialize);
    let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, usize) =
        unsafe { video_slot(list.raw(), slot) };
    unsafe {
        call(
            list.raw(),
            raw,
            if patched.is_empty() {
                std::ptr::null()
            } else {
                patched.as_ptr().cast()
            },
            patched.len(),
        )
    };
    Ok(())
}

unsafe fn encode_frame(
    state: &ReplayState,
    list: &VideoList,
    encoder: ObjectId,
    heap: ObjectId,
    input: &md::VideoEncoderInputArguments,
    output: &md::VideoEncoderOutputArguments,
) -> Result<(), Error> {
    let encoder_raw = state
        .video
        .encoders
        .get(&encoder)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video encoder", encoder))?;
    let heap_raw = state
        .video
        .encoder_heaps
        .get(&heap)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video encoder heap", heap))?;
    let codec = *state
        .video
        .encoder_codecs
        .get(&encoder)
        .ok_or_else(|| missing_video("video encoder codec", encoder))?;
    if input.picture.data.codec() != codec {
        return Err(Error::Windows(
            "Direct3D 12 video encode input codec does not match the encoder".to_owned(),
        ));
    }
    let mut arena = encode_abi::NativeArena::default();
    let native_input = encode_abi::encode_input_to_windows(
        input,
        &|id| resolve_resource_raw(state, id),
        &mut arena,
    )
    .map_err(Error::Windows)?;
    let native_output =
        encode_abi::encode_output_to_windows(output, &|id| resolve_resource_raw(state, id))
            .map_err(Error::Windows)?;
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS,
        *const D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS,
    ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_ENCODE_FRAME) };
    unsafe {
        call(
            list.raw(),
            encoder_raw,
            heap_raw,
            &native_input,
            &native_output,
        )
    };
    drop(arena);
    Ok(())
}

unsafe fn encode_frame1(
    state: &ReplayState,
    list: &VideoList,
    encoder: ObjectId,
    heap: ObjectId,
    input: &md::VideoEncoderInputArguments1,
    output: &md::VideoEncoderOutputArguments1,
) -> Result<(), Error> {
    let encoder_raw = state
        .video
        .encoders
        .get(&encoder)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video encoder", encoder))?;
    let heap_raw = state
        .video
        .encoder_heaps
        .get(&heap)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video encoder heap", heap))?;
    let mut arena = encode_abi::NativeArena::default();
    let native_input = encode_abi::encode_input1_to_windows(
        input,
        &|id| resolve_resource_raw(state, id),
        &mut arena,
    )
    .map_err(Error::Windows)?;
    let native_output = encode_abi::encode_output1_to_windows(
        output,
        &|id| resolve_resource_raw(state, id),
        &|id| resolve_fence_raw(state, id),
        &mut arena,
    )
    .map_err(Error::Windows)?;
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const encode_abi::EncodeFrameInputArguments1,
        *const encode_abi::EncodeFrameOutputArguments1,
    ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_ENCODE_LIST3_SLOTS) };
    unsafe {
        call(
            list.raw(),
            encoder_raw,
            heap_raw,
            &native_input,
            &native_output,
        )
    };
    drop(arena);
    Ok(())
}

unsafe fn resolve_metadata(
    state: &ReplayState,
    list: &VideoList,
    input: &md::VideoEncoderResolveMetadataInput,
    output: &md::VideoEncoderResolveMetadataOutput,
) -> Result<(), Error> {
    let mut arena = encode_abi::NativeArena::default();
    let native_input = encode_abi::resolve_metadata_input_to_windows(
        input,
        &|id| resolve_resource_raw(state, id),
        &mut arena,
    )
    .map_err(Error::Windows)?;
    let native_output = encode_abi::resolve_metadata_output_to_windows(output, &|id| {
        resolve_resource_raw(state, id)
    })
    .map_err(Error::Windows)?;
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS,
        *const D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS,
    ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_ENCODE_RESOLVE_METADATA) };
    unsafe { call(list.raw(), &native_input, &native_output) };
    drop(arena);
    Ok(())
}

unsafe fn resolve_metadata1(
    state: &ReplayState,
    list: &VideoList,
    input: &md::VideoEncoderResolveMetadataInput1,
    output: &md::VideoEncoderResolveMetadataOutput1,
) -> Result<(), Error> {
    let mut arena = encode_abi::NativeArena::default();
    let native_input = encode_abi::resolve_metadata_input1_to_windows(
        input,
        &|id| resolve_resource_raw(state, id),
        &mut arena,
    )
    .map_err(Error::Windows)?;
    let native_output = encode_abi::resolve_metadata_output1_to_windows(output, &|id| {
        resolve_resource_raw(state, id)
    })
    .map_err(Error::Windows)?;
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const encode_abi::ResolveMetadataInputArguments1,
        *const encode_abi::ResolveMetadataOutputArguments1,
    ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_ENCODE_LIST3_SLOTS + 1) };
    unsafe { call(list.raw(), &native_input, &native_output) };
    drop(arena);
    Ok(())
}

unsafe fn resolve_input_layout(
    state: &ReplayState,
    list: &VideoList,
    input: &md::VideoEncoderResolveInputLayoutInput,
    output: &md::VideoEncoderResolveInputLayoutOutput,
) -> Result<(), Error> {
    let mut arena = encode_abi::NativeArena::default();
    let native_input = encode_abi::input_layout_input_to_windows(
        input,
        &|id| resolve_resource_raw(state, id),
        &mut arena,
    )
    .map_err(Error::Windows)?;
    let native_output =
        encode_abi::input_layout_output_to_windows(output, &|id| resolve_resource_raw(state, id))
            .map_err(Error::Windows)?;
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const encode_abi::ResolveInputLayoutInputArguments,
        *const encode_abi::ResolveInputLayoutOutputArguments,
    ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_ENCODE_LIST3_SLOTS + 2) };
    unsafe { call(list.raw(), &native_input, &native_output) };
    drop(arena);
    Ok(())
}

pub(super) fn apply_encoder_cpu_resolve(
    state: &mut ReplayState,
    encoder: ObjectId,
    input: &md::VideoEncoderCpuResolveInput,
    output: &md::VideoEncoderCpuResolveOutput,
) -> Result<(), Error> {
    state.wait_queues_idle()?;
    let encoder_raw = state
        .video
        .encoders
        .get(&encoder)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video encoder", encoder))?;
    if !unsafe { agility::supports_interface(encoder_raw, &encode_abi::IID_VIDEO_ENCODER1) } {
        return Err(Error::Windows(
            "replay video encoder does not expose ID3D12VideoEncoder1 for CPU metadata resolve"
                .to_owned(),
        ));
    }
    let codec = *state
        .video
        .encoder_codecs
        .get(&encoder)
        .ok_or_else(|| missing_video("video encoder codec", encoder))?;
    let mut arena = encode_abi::NativeArena::default();
    let native_input = encode_abi::cpu_resolve_input_to_windows(
        codec,
        input,
        &|id| resolve_resource_raw(state, id),
        &mut arena,
    )
    .map_err(Error::Windows)?;
    let built = encode_abi::build_cpu_resolve_output(output).map_err(Error::Windows)?;
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const encode_abi::ResolveMetadataCpuInputArguments,
        *const encode_abi::ResolveMetadataCpuOutputArguments,
    ) -> HRESULT = unsafe { video_slot(encoder_raw, encode_abi::VIDEO_ENCODER1_RESOLVE_CPU) };
    let result = unsafe { call(encoder_raw, &native_input, built.arguments()) };
    drop(arena);
    if result.0 < 0 {
        return Err(Error::Windows(format!(
            "ResolveEncoderOutputMetadataCPU failed: 0x{:08x}",
            result.0
        )));
    }
    built.verify(output).map_err(Error::Windows)
}

pub(super) fn apply_device_extension_command(
    state: &mut ReplayState,
    extension_command: ObjectId,
    parameters: &md::VideoParameterPayload,
    output: &md::VideoParameterPayload,
) -> Result<(), Error> {
    state.wait_queues_idle()?;
    let command_raw = state
        .video
        .extension_commands
        .get(&extension_command)
        .map(Interface::as_raw)
        .ok_or_else(|| missing_video("video extension command", extension_command))?;
    let patched = patch_parameters(state, parameters)?;
    let mut actual = vec![0u8; output.data.len()];
    with_video_device(&state.device, &ID3D12VideoDevice2::IID, |device| {
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const c_void,
            usize,
            *mut c_void,
            usize,
        ) -> HRESULT = unsafe {
            video_slot(
                device,
                std::mem::offset_of!(ID3D12VideoDevice2_Vtbl, ExecuteExtensionCommand) / 8,
            )
        };
        let result = unsafe {
            call(
                device,
                command_raw,
                if patched.is_empty() {
                    std::ptr::null()
                } else {
                    patched.as_ptr().cast()
                },
                patched.len(),
                if actual.is_empty() {
                    std::ptr::null_mut()
                } else {
                    actual.as_mut_ptr().cast()
                },
                actual.len(),
            )
        };
        if result.0 < 0 {
            return Err(Error::Windows(format!(
                "ExecuteExtensionCommand failed: 0x{:08x}",
                result.0
            )));
        }
        Ok(())
    })?;
    let expected = patch_parameters(state, output)?;
    if actual != expected {
        return Err(Error::Windows(format!(
            "Direct3D 12 video extension command {} output differs from capture",
            extension_command.raw()
        )));
    }
    Ok(())
}

pub(super) fn apply_command(
    state: &mut ReplayState,
    list: &VideoList,
    command: &md::Command,
) -> Result<(), Error> {
    match command {
        md::Command::ClearState { .. } => {
            let call: unsafe extern "system" fn(*mut c_void) =
                unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_CLEAR_STATE) };
            unsafe { call(list.raw()) };
            Ok(())
        }
        md::Command::DescriptorWrites { writes } => super::apply_descriptor_writes(state, writes),
        md::Command::Barrier(barrier) => unsafe { apply_video_barrier(state, list, barrier) },
        md::Command::EnhancedBarriers { barriers } => {
            let prepared = build_barrier_groups(state, barriers)?;
            let slot = list_slot(
                list.kind,
                video_abi::VIDEO_LIST_BARRIER,
                video_abi::VIDEO_ENCODE_BARRIER,
            );
            let call: unsafe extern "system" fn(*mut c_void, u32, *const D3D12_BARRIER_GROUP) =
                unsafe { video_slot(list.raw(), slot) };
            unsafe {
                call(
                    list.raw(),
                    prepared.groups.len() as u32,
                    prepared.groups.as_ptr().cast(),
                )
            };
            drop(prepared);
            record_barrier_states(state, barriers)
        }
        md::Command::FenceWaitBarrier { barriers, fences } => {
            let prepared = build_barrier_groups(state, barriers)?;
            let mut fence_pointers = Vec::with_capacity(fences.len());
            let mut values = Vec::with_capacity(fences.len());
            for fence in fences {
                let object = state.fence(fence.fence)?;
                fence_pointers.push(Interface::as_raw(&object));
                values.push(fence.value);
            }
            let slot = barrier_slots(list.kind).0;
            let call: unsafe extern "system" fn(
                *mut c_void,
                u32,
                *const c_void,
                u32,
                *const *mut c_void,
                *const u64,
            ) = unsafe { video_slot(list.raw(), slot) };
            unsafe {
                call(
                    list.raw(),
                    prepared.groups.len() as u32,
                    if prepared.groups.is_empty() {
                        std::ptr::null()
                    } else {
                        prepared.groups.as_ptr().cast()
                    },
                    fence_pointers.len() as u32,
                    if fence_pointers.is_empty() {
                        std::ptr::null()
                    } else {
                        fence_pointers.as_ptr()
                    },
                    if values.is_empty() {
                        std::ptr::null()
                    } else {
                        values.as_ptr()
                    },
                )
            };
            drop(prepared);
            record_barrier_states(state, barriers)
        }
        md::Command::FenceSignalBarrier {
            barriers,
            fence,
            value,
        } => {
            let fence_object = state.fence(*fence)?;
            let prepared = build_barrier_groups(state, barriers)?;
            let slot = barrier_slots(list.kind).1;
            let call: unsafe extern "system" fn(*mut c_void, u32, *const c_void, *mut c_void, u64) =
                unsafe { video_slot(list.raw(), slot) };
            unsafe {
                call(
                    list.raw(),
                    prepared.groups.len() as u32,
                    if prepared.groups.is_empty() {
                        std::ptr::null()
                    } else {
                        prepared.groups.as_ptr().cast()
                    },
                    Interface::as_raw(&fence_object),
                    *value,
                )
            };
            drop(prepared);
            record_barrier_states(state, barriers)
        }
        md::Command::DiscardResource { resource, region } => {
            let resource_raw = state.resource_raw(*resource)?;
            let rects: Vec<RECT> = region
                .as_ref()
                .map(|region| rects_to_windows(&region.rects))
                .unwrap_or_default();
            let native = region.as_ref().map(|region| D3D12_DISCARD_REGION {
                FirstSubresource: region.first_subresource,
                NumSubresources: region.num_subresources,
                pRects: if rects.is_empty() {
                    std::ptr::null()
                } else {
                    rects.as_ptr()
                },
                NumRects: rects.len() as u32,
            });
            let call: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *const D3D12_DISCARD_REGION,
            ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_DISCARD_RESOURCE) };
            unsafe {
                call(
                    list.raw(),
                    resource_raw,
                    native.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                )
            };
            Ok(())
        }
        md::Command::BeginQuery {
            heap,
            query_type,
            index,
        } => {
            let heap = state
                .query_heaps
                .get(heap)
                .ok_or(Error::MissingQueryHeap { heap: heap.raw() })?;
            let call: unsafe extern "system" fn(*mut c_void, *mut c_void, D3D12_QUERY_TYPE, u32) =
                unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_BEGIN_QUERY) };
            unsafe {
                call(
                    list.raw(),
                    Interface::as_raw(heap),
                    D3D12_QUERY_TYPE(*query_type as i32),
                    *index,
                )
            };
            Ok(())
        }
        md::Command::EndQuery {
            heap,
            query_type,
            index,
        } => {
            let heap = state
                .query_heaps
                .get(heap)
                .ok_or(Error::MissingQueryHeap { heap: heap.raw() })?;
            let call: unsafe extern "system" fn(*mut c_void, *mut c_void, D3D12_QUERY_TYPE, u32) =
                unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_END_QUERY) };
            unsafe {
                call(
                    list.raw(),
                    Interface::as_raw(heap),
                    D3D12_QUERY_TYPE(*query_type as i32),
                    *index,
                )
            };
            Ok(())
        }
        md::Command::ResolveQueryData {
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        } => {
            let heap = state
                .query_heaps
                .get(heap)
                .ok_or(Error::MissingQueryHeap { heap: heap.raw() })?;
            let destination = state.resource_raw(*destination)?;
            let call: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                D3D12_QUERY_TYPE,
                u32,
                u32,
                *mut c_void,
                u64,
            ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_RESOLVE_QUERY_DATA) };
            unsafe {
                call(
                    list.raw(),
                    Interface::as_raw(heap),
                    D3D12_QUERY_TYPE(*query_type as i32),
                    *start_index,
                    *query_count,
                    destination,
                    *destination_offset,
                )
            };
            Ok(())
        }
        md::Command::SetPredication {
            buffer,
            offset,
            operation,
        } => {
            let buffer_raw = match buffer {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let call: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                u64,
                D3D12_PREDICATION_OP,
            ) = unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_SET_PREDICATION) };
            unsafe {
                call(
                    list.raw(),
                    buffer_raw,
                    *offset,
                    D3D12_PREDICATION_OP(*operation as i32),
                )
            };
            Ok(())
        }
        md::Command::Marker(marker) => {
            let data = if marker.data.is_empty() {
                std::ptr::null()
            } else {
                marker.data.as_ptr().cast()
            };
            let size = marker.data.len() as u32;
            match marker.kind {
                md::MarkerKind::Set => {
                    let call: unsafe extern "system" fn(*mut c_void, u32, *const c_void, u32) =
                        unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_SET_MARKER) };
                    unsafe { call(list.raw(), marker.metadata, data, size) };
                }
                md::MarkerKind::Begin => {
                    let call: unsafe extern "system" fn(*mut c_void, u32, *const c_void, u32) =
                        unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_BEGIN_EVENT) };
                    unsafe { call(list.raw(), marker.metadata, data, size) };
                }
                md::MarkerKind::End => {
                    let call: unsafe extern "system" fn(*mut c_void) =
                        unsafe { video_slot(list.raw(), video_abi::VIDEO_LIST_END_EVENT) };
                    unsafe { call(list.raw()) };
                }
            }
            Ok(())
        }
        md::Command::WriteBufferImmediate { values, modes } => {
            let mut converted = Vec::with_capacity(values.len());
            for value in values {
                let gpu_base = state
                    .resources
                    .get(&value.resource)
                    .ok_or(Error::MissingResource {
                        resource: value.resource.raw(),
                    })?
                    .gpu_base;
                converted.push(D3D12_WRITEBUFFERIMMEDIATE_PARAMETER {
                    Dest: gpu_base + value.offset,
                    Value: value.value,
                });
            }
            let converted_modes: Vec<D3D12_WRITEBUFFERIMMEDIATE_MODE> = modes
                .iter()
                .map(|mode| D3D12_WRITEBUFFERIMMEDIATE_MODE(*mode as i32))
                .collect();
            let slot = list_slot(
                list.kind,
                video_abi::VIDEO_LIST_WRITE_BUFFER_IMMEDIATE,
                video_abi::VIDEO_ENCODE_WRITE_BUFFER_IMMEDIATE,
            );
            let call: unsafe extern "system" fn(
                *mut c_void,
                u32,
                *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER,
                *const D3D12_WRITEBUFFERIMMEDIATE_MODE,
            ) = unsafe { video_slot(list.raw(), slot) };
            unsafe {
                call(
                    list.raw(),
                    converted.len() as u32,
                    if converted.is_empty() {
                        std::ptr::null()
                    } else {
                        converted.as_ptr()
                    },
                    if converted_modes.is_empty() {
                        std::ptr::null()
                    } else {
                        converted_modes.as_ptr()
                    },
                )
            };
            Ok(())
        }
        md::Command::VideoDecodeFrame { .. } => {
            if list.kind != ListKind::Decode {
                return Err(Error::Windows(
                    "Direct3D 12 video decode replay reached a non-decode command list".to_owned(),
                ));
            }
            unsafe { call_decode_frame(state, list, command) }
        }
        md::Command::VideoProcessFrames { .. } => {
            if list.kind != ListKind::Process {
                return Err(Error::Windows(
                    "Direct3D 12 video process replay reached a non-process command list"
                        .to_owned(),
                ));
            }
            unsafe { call_process_frames(state, list, command) }
        }
        md::Command::VideoEstimateMotion { .. } => unsafe {
            apply_estimate_motion(state, list, command)
        },
        md::Command::VideoResolveMotionVectorHeap { .. } => unsafe {
            apply_resolve_motion(state, list, command)
        },
        md::Command::VideoInitializeExtensionCommand {
            extension_command,
            parameters,
        } => unsafe { apply_extension_command(state, list, *extension_command, parameters, true) },
        md::Command::VideoExecuteExtensionCommand {
            extension_command,
            parameters,
        } => unsafe { apply_extension_command(state, list, *extension_command, parameters, false) },
        md::Command::VideoEncodeFrame {
            encoder,
            heap,
            input,
            output,
        } => {
            if list.kind != ListKind::Encode {
                return Err(Error::Windows(
                    "Direct3D 12 video encode replay reached a non-encode command list".to_owned(),
                ));
            }
            unsafe { encode_frame(state, list, *encoder, *heap, input, output) }
        }
        md::Command::VideoEncodeFrame1 {
            encoder,
            heap,
            input,
            output,
        } => {
            if list.kind != ListKind::Encode {
                return Err(Error::Windows(
                    "Direct3D 12 video encode replay reached a non-encode command list".to_owned(),
                ));
            }
            unsafe { encode_frame1(state, list, *encoder, *heap, input, output) }
        }
        md::Command::VideoResolveEncoderOutputMetadata { input, output } => {
            if list.kind != ListKind::Encode {
                return Err(Error::Windows(
                    "Direct3D 12 video encode replay reached a non-encode command list".to_owned(),
                ));
            }
            unsafe { resolve_metadata(state, list, input, output) }
        }
        md::Command::VideoResolveEncoderOutputMetadata1 { input, output } => {
            if list.kind != ListKind::Encode {
                return Err(Error::Windows(
                    "Direct3D 12 video encode replay reached a non-encode command list".to_owned(),
                ));
            }
            unsafe { resolve_metadata1(state, list, input, output) }
        }
        md::Command::VideoResolveEncoderInputParamLayout { input, output } => {
            if list.kind != ListKind::Encode {
                return Err(Error::Windows(
                    "Direct3D 12 video encode replay reached a non-encode command list".to_owned(),
                ));
            }
            unsafe { resolve_input_layout(state, list, input, output) }
        }
        md::Command::VideoSetProtectedSession { session } => {
            let session = session_raw(state, *session)?;
            let slot = list_slot(
                list.kind,
                video_abi::VIDEO_LIST_SET_SESSION,
                video_abi::VIDEO_ENCODE_SET_SESSION,
            );
            let call: unsafe extern "system" fn(*mut c_void, *mut c_void) =
                unsafe { video_slot(list.raw(), slot) };
            unsafe { call(list.raw(), session) };
            Ok(())
        }
        _ => Err(Error::Windows(
            "Direct3D 12 replay encountered a command that cannot execute on a video command list"
                .to_owned(),
        )),
    }
}
