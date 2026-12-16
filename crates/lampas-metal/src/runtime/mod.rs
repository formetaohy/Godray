mod hook;
mod metadata;
mod mtl4;
mod replay;
mod snapshot;
mod state;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}

pub use replay::{profile, replay, shader_trace};
