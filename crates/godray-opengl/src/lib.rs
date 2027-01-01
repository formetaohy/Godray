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
    options: &godray_model::replay::ReplayOptions,
) -> Result<godray_model::replay::ReplayOutcome, Error> {
    replay::replay(capture, frame, options)
}

#[cfg(not(windows))]
pub fn replay(
    _capture: &Capture,
    _frame: u32,
    _options: &godray_model::replay::ReplayOptions,
) -> Result<godray_model::replay::ReplayOutcome, Error> {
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
) -> Result<godray_model::replay::Profile, Error> {
    replay::profile(capture, frame, validate, counters)
}

#[cfg(not(windows))]
pub fn profile(
    _capture: &Capture,
    _frame: u32,
    _validate: bool,
    _counters: bool,
) -> Result<godray_model::replay::Profile, Error> {
    Err(Error::Windows(
        "OpenGL profiling is only available on Windows".to_owned(),
    ))
}

#[cfg(windows)]
pub fn overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, Error> {
    replay::overdraw(capture, frame, event, width, height, validate)
}

#[cfg(not(windows))]
pub fn overdraw(
    _capture: &Capture,
    _frame: u32,
    _event: u32,
    _width: u32,
    _height: u32,
    _validate: bool,
) -> Result<godray_model::OverdrawSamples, Error> {
    Err(Error::Windows(
        "OpenGL overdraw is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn attach() -> Result<(), String> {
    Ok(())
}
