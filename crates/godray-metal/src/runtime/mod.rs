mod hook;
mod metadata;
mod mtl4;
mod replay;
mod snapshot;
mod state;
mod tensor;
mod validation;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}

pub use replay::{
    event_content, mesh_capture, meshstage_capture, profile, replay, shader_access_trace,
    shader_instrumentation, shader_instrumentation_batch, shader_messages, shader_trace,
    tess_capture,
};
pub use validation::prepare as prepare_validation;
