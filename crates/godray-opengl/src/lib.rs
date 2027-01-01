mod capture;
mod error;
pub use capture::*;
pub use error::Error;

#[cfg(windows)]
mod attach;
#[cfg(windows)]
mod gl;
#[cfg(windows)]
mod hooks;
#[cfg(windows)]
mod replay;
#[cfg(windows)]
mod state;

#[cfg(windows)]
pub use attach::attach;

#[cfg(windows)]
pub fn replay(
    capture: &Capture,
    frame: u32,
    options: &godray_windows::ReplayOptions,
) -> Result<godray_windows::ReplayOutcome, Error> {
    replay::replay(capture, frame, options)
}

#[cfg(not(windows))]
pub fn replay(
    _capture: &Capture,
    _frame: u32,
    _options: &godray_windows::ReplayOptions,
) -> Result<godray_windows::ReplayOutcome, Error> {
    Err(Error::Windows(
        "OpenGL replay is only available on Windows".to_owned(),
    ))
}

#[cfg(windows)]
pub fn profile(
    capture: &Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<godray_windows::Profile, Error> {
    replay::profile(capture, frame, validate, counters)
}

#[cfg(not(windows))]
pub fn profile(
    _capture: &Capture,
    _frame: u32,
    _validate: bool,
    _counters: bool,
) -> Result<godray_windows::Profile, Error> {
    Err(Error::Windows(
        "OpenGL profiling is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn attach() -> Result<(), String> {
    Ok(())
}
