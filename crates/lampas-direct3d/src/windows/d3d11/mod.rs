mod capture;
mod content;
pub mod mesh;
mod msaa;
mod replay;
mod trace;
mod translate;

pub(crate) use capture::{
    ORIGINAL_CREATE_DEVICE, ORIGINAL_CREATE_DEVICE_AND_SWAP_CHAIN, attach,
    create_device_and_swap_chain_hook, create_device_hook,
};
pub use mesh::capture_mesh;
pub use replay::{profile, read_stream_output_vertices, replay};
pub use trace::shader_trace;

pub(crate) fn device_active() -> bool {
    capture::device_active()
}

pub(crate) fn unwrap_pointer(pointer: *mut std::ffi::c_void) -> Option<*mut std::ffi::c_void> {
    capture::unwrap_pointer(pointer)
}

pub(crate) unsafe fn wrap_factory_swapchain(
    inner: *mut std::ffi::c_void,
    desc: lampas_model::direct3d::SwapchainDesc,
) -> *mut std::ffi::c_void {
    unsafe { capture::wrap_factory_swapchain(inner, desc) }
}
