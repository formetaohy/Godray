use std::ffi::OsString;
use std::path::{Path, PathBuf};

use godray_core::ObjectId;
use godray_image::{ImageAspect, PixelFormat};
use godray_model::capability::CapabilityDiagnostic;

pub mod access;
pub mod access_trace;
pub mod file;
pub mod instrumentation;
pub mod layout;
pub mod mesh;
pub mod meshstage;
pub mod message;
mod probe;
pub mod slices;
pub mod tess;
pub mod trace;
pub mod validation;

pub use validation::{ValidationReport, validation_text};

#[cfg(target_os = "macos")]
mod runtime;

#[cfg(not(target_os = "macos"))]
pub fn prepare_validation() -> Result<(), file::Error> {
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn prepare_validation() -> Result<(), file::Error> {
    runtime::prepare_validation()
}

pub const LIBRARY_ENV: &str = "GODRAY_METAL_LIBRARY";
pub const INSERT_LIBRARIES_ENV: &str = "DYLD_INSERT_LIBRARIES";

pub fn msl_compile_options(
    library: &godray_model::metal::Library,
) -> godray_shader::msl::CompileOptions {
    godray_shader::msl::CompileOptions {
        language_version: library.compile_options.metal_version(),
        macros: library.compile_options.macro_definitions(),
    }
}

pub fn library_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "godray_metal.dll"
    } else if cfg!(target_os = "macos") {
        "libgodray_metal.dylib"
    } else {
        "libgodray_metal.so"
    }
}

pub fn resolve_library(executable_dir: &Path) -> Result<Option<PathBuf>, file::Error> {
    if let Some(configured) = std::env::var_os(LIBRARY_ENV) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Ok(Some(path));
        }
        return Err(file::Error::Metal(format!(
            "Metal capture library override does not exist: {}",
            path.display()
        )));
    }
    let candidate = executable_dir.join(library_file_name());
    Ok(candidate.is_file().then_some(candidate))
}

pub fn injection_environment(library: &Path) -> Vec<(OsString, OsString)> {
    let joined = match std::env::var_os(INSERT_LIBRARIES_ENV) {
        Some(existing) if !existing.is_empty() => {
            let mut value = library.as_os_str().to_owned();
            value.push(":");
            value.push(existing);
            value
        }
        _ => library.as_os_str().to_owned(),
    };
    vec![(OsString::from(INSERT_LIBRARIES_ENV), joined)]
}

pub fn apply_injection_environment(
    command: &mut std::process::Command,
    executable_dir: &Path,
    validation: bool,
) -> Result<(), file::Error> {
    #[cfg(target_os = "macos")]
    {
        if let Some(library) = resolve_library(executable_dir)? {
            for (key, value) in injection_environment(&library) {
                command.env(key, value);
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = executable_dir;
    }
    if validation {
        command.env("MTL_DEBUG_LAYER", "1");
        command.env("MTL_DEBUG_LAYER_ERROR_MODE", "nslog");
        command.env("MTL_DEBUG_LAYER_WARNING_MODE", "nslog");
        command.env("MTL_SHADER_VALIDATION", "1");
        command.env("MTL_SHADER_VALIDATION_REPORT_TO_STDERR", "1");
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstrumentedShader {
    Source(String),
    Metallib(Vec<u8>),
}

impl InstrumentedShader {
    pub fn source(&self) -> Option<&str> {
        match self {
            Self::Source(source) => Some(source),
            Self::Metallib(_) => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EventContent {
    pub data: Vec<u8>,
    pub validation: Option<ValidationReport>,
}

#[derive(Clone, Debug, Default)]
pub struct ComparisonDifference {
    pub resource: u32,
    pub differing: u64,
    pub compared: u64,
    pub max_difference: u8,
    pub first_difference: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub resources: usize,
    pub bytes: u64,
    pub differing: u64,
    pub tolerated: u64,
    pub differing_resources: Vec<u32>,
    pub differences: Vec<ComparisonDifference>,
    pub images: Vec<godray_image::ImageDifferenceRecord>,
    pub identical: bool,
    pub proven: bool,
    pub validation: Option<ValidationReport>,
    pub warnings: Vec<String>,
    pub capabilities: Vec<CapabilityDiagnostic>,
}

#[derive(Clone, Debug)]
pub struct ReplayImage {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ReplayOutput {
    pub comparison: Comparison,
    pub image: Option<ReplayImage>,
    pub target: Option<ObjectId>,
}

#[derive(Clone, Debug)]
pub struct ReplayOptions {
    pub compare: bool,
    pub validate: bool,
    pub boundary: Option<u32>,
    pub target: Option<ObjectId>,
    pub state: godray_model::StateOverride,
    pub image_compare: Option<godray_image::ImageCompareOptions>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfilePhase {
    pub name: &'static str,
    pub nanos: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub frame: u32,
    pub phases: Vec<ProfilePhase>,
    pub commands: usize,
    pub resources: usize,
    pub submissions: usize,
    pub total_nanos: u64,
    pub validation: Option<ValidationReport>,
    pub samples: Option<Vec<godray_model::profile::ProfileSample>>,
    pub diagnostics: Vec<String>,
    pub capabilities: Vec<CapabilityDiagnostic>,
}

#[cfg(target_os = "macos")]
pub fn mesh_capture(
    capture: &file::Capture,
    frame: u32,
    event: u32,
) -> Result<mesh::MeshExtraction, file::Error> {
    runtime::mesh_capture(capture, frame, event)
}

#[cfg(not(target_os = "macos"))]
pub fn mesh_capture(
    _capture: &file::Capture,
    _frame: u32,
    _event: u32,
) -> Result<mesh::MeshExtraction, file::Error> {
    Err(file::Error::Metal(
        "Metal mesh capture is only available on macOS".to_owned(),
    ))
}

#[cfg(target_os = "macos")]
pub fn meshstage_capture(
    capture: &file::Capture,
    frame: u32,
    event: u32,
) -> Result<meshstage::MeshStageExtraction, file::Error> {
    runtime::meshstage_capture(capture, frame, event)
}

#[cfg(not(target_os = "macos"))]
pub fn meshstage_capture(
    _capture: &file::Capture,
    _frame: u32,
    _event: u32,
) -> Result<meshstage::MeshStageExtraction, file::Error> {
    Err(file::Error::Metal(
        "Metal mesh shader capture is only available on macOS".to_owned(),
    ))
}

#[cfg(target_os = "macos")]
pub fn tess_capture(
    capture: &file::Capture,
    frame: u32,
    event: u32,
) -> Result<tess::TessExtraction, file::Error> {
    runtime::tess_capture(capture, frame, event)
}

#[cfg(not(target_os = "macos"))]
pub fn tess_capture(
    _capture: &file::Capture,
    _frame: u32,
    _event: u32,
) -> Result<tess::TessExtraction, file::Error> {
    Err(file::Error::Metal(
        "Metal tessellation capture is only available on macOS".to_owned(),
    ))
}

#[cfg(target_os = "macos")]
pub fn replay(
    capture: &file::Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutput, file::Error> {
    runtime::replay(capture, frame, options)
}

#[cfg(not(target_os = "macos"))]
pub fn replay(
    _capture: &file::Capture,
    _frame: u32,
    _options: &ReplayOptions,
) -> Result<ReplayOutput, file::Error> {
    Err(file::Error::Metal(
        "Metal replay is only available on macOS".to_owned(),
    ))
}

#[cfg(target_os = "macos")]
pub fn event_content(
    capture: &file::Capture,
    frame: u32,
    event: u32,
    resource: ObjectId,
    validate: bool,
) -> Result<EventContent, file::Error> {
    runtime::event_content(capture, frame, event, resource, validate)
}

#[cfg(not(target_os = "macos"))]
pub fn event_content(
    _capture: &file::Capture,
    _frame: u32,
    _event: u32,
    _resource: ObjectId,
    _validate: bool,
) -> Result<EventContent, file::Error> {
    Err(file::Error::Metal(
        "Metal replay is only available on macOS".to_owned(),
    ))
}

#[cfg(target_os = "macos")]
pub fn profile(
    capture: &file::Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<Profile, file::Error> {
    runtime::profile(capture, frame, validate, counters)
}

#[cfg(not(target_os = "macos"))]
pub fn profile(
    _capture: &file::Capture,
    _frame: u32,
    _validate: bool,
    _counters: bool,
) -> Result<Profile, file::Error> {
    Err(file::Error::Metal(
        "Metal profile is only available on macOS".to_owned(),
    ))
}
