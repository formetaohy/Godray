mod api;

pub use api::*;
pub use godray_model::OverdrawRequest;

pub const CAPTURE_ACTIVE_ENV: &str = "GODRAY_CAPTURE";
pub const HOOK_LIBRARY_ENV: &str = "GODRAY_HOOK_LIBRARY";

pub fn hook_library_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "godray_hook.dll"
    } else {
        "libgodray_hook.so"
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("windows: {0}")]
    Windows(String),
}

#[cfg(windows)]
pub mod hooks;

#[cfg(windows)]
pub mod inject;
#[cfg(windows)]
pub use inject::spawn_captured;
