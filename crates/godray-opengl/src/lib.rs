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

#[cfg(windows)]
pub fn overdraw_batch(
    capture: &Capture,
    frame: u32,
    requests: &[godray_model::OverdrawRequest],
    validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    replay::overdraw_batch(capture, frame, requests, validate)
}

#[cfg(not(windows))]
pub fn overdraw_batch(
    _capture: &Capture,
    _frame: u32,
    _requests: &[godray_model::OverdrawRequest],
    _validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    Vec::new()
}

#[cfg(windows)]
pub fn history_probe(
    capture: &Capture,
    frame: u32,
    probes: &[(u32, Vec<godray_core::ObjectId>)],
) -> Result<Vec<std::collections::BTreeMap<godray_core::ObjectId, Vec<u8>>>, Error> {
    replay::history_probe(capture, frame, probes)
}

#[cfg(not(windows))]
pub fn history_probe(
    _capture: &Capture,
    _frame: u32,
    _probes: &[(u32, Vec<godray_core::ObjectId>)],
) -> Result<Vec<std::collections::BTreeMap<godray_core::ObjectId, Vec<u8>>>, Error> {
    Err(Error::Windows(
        "OpenGL history probing is only available on Windows".to_owned(),
    ))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportPrimitiveKind {
    Point,
    Line,
    Triangle,
}

#[derive(Clone, Debug)]
pub struct ExportPrimitive {
    pub kind: ExportPrimitiveKind,
    pub vertices: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct ExportedMesh {
    pub instance: u32,
    pub instances: u32,
    pub vertices: u32,
    pub positions: Vec<[f32; 4]>,
    pub primitives: Vec<ExportPrimitive>,
    pub indexed: bool,
    pub indirect: bool,
}

#[cfg(windows)]
pub fn export_mesh(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    validate: bool,
) -> Result<ExportedMesh, Error> {
    replay::export_mesh(capture, frame, event, instance, validate)
}

#[cfg(not(windows))]
pub fn export_mesh(
    _capture: &Capture,
    _frame: u32,
    _event: u32,
    _instance: u32,
    _validate: bool,
) -> Result<ExportedMesh, Error> {
    Err(Error::Windows(
        "OpenGL geometry export is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn attach() -> Result<(), String> {
    Ok(())
}
