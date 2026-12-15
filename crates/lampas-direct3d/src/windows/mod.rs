#[cfg(windows)]
mod inject;

#[cfg(windows)]
mod agility;
#[cfg(windows)]
mod barrier;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod d3d11;
#[cfg(windows)]
mod export;
#[cfg(windows)]
mod multisample;
#[cfg(windows)]
mod replay;
#[cfg(windows)]
mod shader;
#[cfg(windows)]
mod texture;
#[cfg(windows)]
mod translate;
#[cfg(windows)]
mod write;

#[cfg(windows)]
pub use capture::lampas_direct3d_attach;
#[cfg(windows)]
pub use d3d11::{
    profile as profile_d3d11, read_buffers_at_event as read_buffers_at_event_d3d11,
    read_stream_output_vertices as read_stream_output_vertices_d3d11, replay as replay_d3d11,
};
#[cfg(windows)]
pub use inject::spawn_captured;
#[cfg(windows)]
pub use replay::{
    Comparison, Profile, ProfilePhase, ValidationReport, profile, read_buffers_at_event, replay,
};
#[cfg(windows)]
pub use shader::disassemble_dxil;

#[cfg(not(windows))]
pub fn spawn_captured(
    command: &mut std::process::Command,
    _library: &std::path::Path,
) -> Result<std::process::Child, crate::file::Error> {
    command.spawn().map_err(crate::file::Error::Io)
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct ValidationReport {
    pub messages: Vec<String>,
    pub errors: usize,
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub resources: usize,
    pub bytes: u64,
    pub differing: u64,
    pub differing_resources: Vec<u32>,
    pub identical: bool,
    pub validation: Option<ValidationReport>,
    pub warnings: Vec<String>,
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct ProfilePhase {
    pub name: &'static str,
    pub nanos: u64,
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub frame: u32,
    pub phases: Vec<ProfilePhase>,
    pub commands: usize,
    pub resources: usize,
    pub submissions: usize,
    pub total_nanos: u64,
    pub validation: Option<ValidationReport>,
}

#[cfg(not(windows))]
pub fn profile(
    _capture: &crate::file::Capture,
    _frame: u32,
    _validate: bool,
) -> Result<Profile, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn disassemble_dxil(_code: &[u8]) -> Result<String, String> {
    Err("Direct3D 12 shader disassembly is only available on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn replay(
    _capture: &crate::file::Capture,
    _frame: u32,
    _compare: bool,
    _validate: bool,
) -> Result<Comparison, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn profile_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _validate: bool,
) -> Result<Profile, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn read_buffers_at_event(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
    _buffers: &[lampas_core::ObjectId],
) -> Result<std::collections::BTreeMap<lampas_core::ObjectId, Vec<u8>>, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn read_buffers_at_event_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
    _buffers: &[lampas_core::ObjectId],
) -> Result<std::collections::BTreeMap<lampas_core::ObjectId, Vec<u8>>, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn read_stream_output_vertices(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
) -> Result<std::collections::BTreeMap<lampas_core::ObjectId, u64>, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn replay_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _compare: bool,
    _validate: bool,
) -> Result<Comparison, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}
