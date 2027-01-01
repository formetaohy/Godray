pub mod frame;
pub mod layer;

pub mod acceleration;
pub mod access;
pub mod address;
pub mod bordercolor;
pub mod cage;
pub mod content;
pub mod context;
pub mod counts;
pub mod descriptor;
pub mod device;
pub mod driver_state;
pub mod error;
pub mod external;
pub mod federation;
pub mod format;
pub mod frameboundary;
pub mod history;
pub mod hostdescriptor;
pub mod hostimage;
pub mod hostrt;
pub mod indirect;
pub mod instrument;
mod lower;
pub mod mapping;
pub mod mesh;
pub mod message;
pub mod multisample;
pub mod object;
pub mod overdraw;
pub mod overrides;
pub mod patch;
pub mod pipeline;
pub mod postgs;
pub mod posttes;
pub mod postvs;
pub mod profile;
pub mod realm;
pub mod replay;
mod sampler;
pub mod scan;
pub mod schedule;
mod shader_probe;
pub mod trace;
pub mod transfer;
pub mod verify;
pub mod video;

pub use device::{DevicePlan, Requirements};
pub use error::Error;
pub use federation::{Federation, used_devices};
pub use overrides::Overrides;
pub use replay::{
    Boundary, BufferRange, BufferRead, Comparison, ImageReadback, Options, ProbeResult, Profile,
    ProfileSpan, QueryComparison, Report, ValidationReport, merge_validation, profile_frame,
    read_buffers, read_content, replay, replay_with_federation, replay_with_shared_federation,
    replay_with_shared_federation_and_model,
};

pub(crate) fn load_device_proc<T>(
    instance: &ash::Instance,
    device: &ash::Device,
    name: &std::ffi::CStr,
) -> Option<T> {
    let pointer = unsafe { instance.get_device_proc_addr(device.handle(), name.as_ptr()) }?;
    Some(unsafe { std::mem::transmute_copy::<ash::vk::PFN_vkVoidFunction, T>(&Some(pointer)) })
}
