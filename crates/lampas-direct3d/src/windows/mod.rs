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
mod dxc;
#[cfg(windows)]
mod export;
#[cfg(windows)]
mod multisample;
#[cfg(windows)]
mod reflection;
mod replay;
pub mod root_signature;
#[cfg(windows)]
mod runtime;
#[cfg(windows)]
mod shader;
#[cfg(windows)]
mod texture;
#[cfg(windows)]
mod trace;
#[cfg(windows)]
mod translate;
#[cfg(windows)]
mod video;
mod video_encode;
#[cfg(windows)]
mod write;

#[cfg(windows)]
pub use capture::lampas_direct3d_attach;
#[cfg(windows)]
pub use d3d11::{
    VertexOutputOutcome as VertexOutputOutcomeD3d11, profile as profile_d3d11,
    read_stream_output_vertices as read_stream_output_vertices_d3d11, replay as replay_d3d11,
    shader_trace as shader_trace_d3d11, vertex_output as vertex_output_d3d11,
};
#[cfg(windows)]
pub use inject::spawn_captured;
#[cfg(windows)]
pub use reflection::reflect_shader as reflect_d3d12_shader;
#[cfg(windows)]
pub use replay::vertex_output;
pub use replay::{
    Comparison, Profile, ProfilePhase, ValidationReport, profile, replay, shader_trace,
};
#[cfg(windows)]
pub use shader::disassemble_dxil;
#[cfg(windows)]
pub use trace::VertexOutputOutcome;

use std::collections::BTreeMap;

use lampas_core::ObjectId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayVariantKind {
    DepthTestDisabled,
    StencilTestDisabled,
    CullingDisabled,
    WriteMaskDisabled { slot: u32 },
    BlendDisabled { slot: u32 },
}

impl ReplayVariantKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::DepthTestDisabled => "depthTestDisabled",
            Self::StencilTestDisabled => "stencilTestDisabled",
            Self::CullingDisabled => "cullingDisabled",
            Self::WriteMaskDisabled { .. } => "writeMaskDisabled",
            Self::BlendDisabled { .. } => "blendDisabled",
        }
    }

    pub const fn blocker(self) -> &'static str {
        match self {
            Self::DepthTestDisabled => "depth test",
            Self::StencilTestDisabled => "stencil test",
            Self::CullingDisabled => "face culling",
            Self::WriteMaskDisabled { .. } => "color write mask",
            Self::BlendDisabled { .. } => "blend",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayVariant {
    pub event: u32,
    pub kind: ReplayVariantKind,
}

#[derive(Clone, Debug, Default)]
pub struct ReplayOptions {
    pub compare: bool,
    pub validate: bool,
    pub boundary: Option<u32>,
    pub readback: Vec<ObjectId>,
    pub variant: Option<ReplayVariant>,
}

#[derive(Clone, Debug, Default)]
pub struct ReplayOutcome {
    pub comparison: Comparison,
    pub readback: BTreeMap<ObjectId, Vec<u8>>,
}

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
    pub samples: Option<Vec<lampas_model::profile::ProfileSample>>,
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
    _options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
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
    _options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn shader_trace_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_model::direct3d11::ShaderStage,
    _invocation: lampas_shader::trace::Invocation,
    _validate: bool,
    _capacity: u32,
) -> Result<lampas_shader::trace::Trace, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 shader trace is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn shader_trace(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_shader::trace::TraceStage,
    _invocation: lampas_shader::trace::Invocation,
    _export: Option<&str>,
    _validate: bool,
    _capacity: u32,
) -> Result<lampas_shader::trace::Trace, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 shader trace is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub struct VertexOutputOutcome {
    pub output: lampas_shader::vsout::VertexOutput,
    pub bytes: Vec<u8>,
}

#[cfg(not(windows))]
pub fn vertex_output(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
    _mapping: &lampas_shader::vsout::VertexMapping,
    _slots: u64,
) -> Result<VertexOutputOutcome, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 vertex output export is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub struct VertexOutputOutcomeD3d11 {
    pub output: lampas_shader::vsout::VertexOutput,
    pub bytes: Vec<u8>,
}

#[cfg(not(windows))]
pub fn vertex_output_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
    _mapping: &lampas_shader::vsout::VertexMapping,
    _slots: u64,
) -> Result<VertexOutputOutcomeD3d11, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 vertex output export is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn reflect_d3d12_shader(
    _bytecode: &[u8],
    _stage: lampas_shader::reflect::ShaderStage,
) -> Result<Option<lampas_shader::dxbc::reflect::Reflection>, String> {
    Err("Direct3D 12 DXIL reflection is only available on Windows".to_owned())
}
