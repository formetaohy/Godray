mod access;
mod capture;
mod content;
mod instrumentation;
mod mesh;
mod message;
mod msaa;
mod query;
mod query_capture;
mod reference;
mod replay;
mod shader;
mod snapshot;
mod trace;
mod translate;

pub use access::{dynamic_access, dynamic_access_frame, dynamic_access_frame_events};
pub(crate) use capture::{
    DeviceOwner, ORIGINAL_CREATE_DEVICE, ORIGINAL_CREATE_DEVICE_AND_SWAP_CHAIN, attach,
    create_device_and_swap_chain_hook, create_device_hook, device_owner, is_foreign_device,
    register_foreign_device,
};
pub use instrumentation::{instrumentation, overdraw, overdraw_batch, shader_instrumentation};
pub use mesh::{capture_mesh, capture_meshes};
pub use message::messages;
pub use replay::{
    history_probe, profile, read_stream_output_vertices, replay, stream_output_vertices,
};
pub use trace::{shader_trace, shader_trace_scope};

pub(crate) fn unwrap_pointer(pointer: *mut std::ffi::c_void) -> Option<*mut std::ffi::c_void> {
    capture::unwrap_pointer(pointer)
}

pub(crate) unsafe fn wrap_factory_swapchain(
    inner: *mut std::ffi::c_void,
    desc: godray_model::direct3d::SwapchainDesc,
) -> *mut std::ffi::c_void {
    unsafe { capture::wrap_factory_swapchain(inner, desc) }
}
