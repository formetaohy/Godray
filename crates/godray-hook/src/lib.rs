#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "system" fn godray_attach() -> u32 {
    if std::env::var_os(godray_windows::CAPTURE_ACTIVE_ENV).as_deref()
        != Some(std::ffi::OsStr::new("1"))
    {
        return 0;
    }
    if let Err(message) = godray_direct3d::attach() {
        eprintln!("w {message}");
        return 1;
    }
    if let Err(message) = godray_opengl::attach() {
        eprintln!("w {message}");
        return 1;
    }
    if let Err(message) = godray_windows::hooks::install() {
        eprintln!("w {message}");
        return 1;
    }
    godray_windows::inject::spawn_child_watcher();
    0
}

#[cfg(not(windows))]
#[unsafe(no_mangle)]
pub extern "system" fn godray_attach() -> u32 {
    0
}
