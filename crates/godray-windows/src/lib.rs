pub const CAPTURE_ACTIVE_ENV: &str = "GODRAY_CAPTURE";
pub const HOOK_LIBRARY_ENV: &str = "GODRAY_HOOK_LIBRARY";
pub const APIS_ENV: &str = "GODRAY_APIS";

#[cfg(windows)]
fn api_enabled(name: &str) -> bool {
    let configured = std::env::var(APIS_ENV).unwrap_or_default();
    configured.is_empty() || configured.split(',').any(|api| api == name)
}

pub fn hook_library_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "godray_windows.dll"
    } else {
        "libgodray_windows.so"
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
pub mod inject;
#[cfg(windows)]
pub use inject::spawn_captured;

#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "system" fn godray_attach() -> u32 {
    if std::env::var_os(CAPTURE_ACTIVE_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        return 0;
    }
    if api_enabled("direct3d")
        && let Err(message) = godray_direct3d::attach()
    {
        eprintln!("w {message}");
        return 1;
    }
    if api_enabled("opengl")
        && let Err(message) = godray_opengl::attach()
    {
        eprintln!("w {message}");
        return 1;
    }
    if let Err(message) = godray_core::hook::install() {
        eprintln!("w {message}");
        return 1;
    }
    inject::spawn_child_watcher();
    0
}

#[cfg(not(windows))]
#[unsafe(no_mangle)]
pub extern "system" fn godray_attach() -> u32 {
    0
}
