use std::ffi::OsString;
use std::path::{Path, PathBuf};

use lampas_core::ObjectId;
use lampas_image::{ImageAspect, PixelFormat};

pub mod file;
pub mod layout;

#[cfg(target_os = "macos")]
mod runtime;

pub const LIBRARY_ENV: &str = "LAMPAS_METAL_LIBRARY";
pub const INSERT_LIBRARIES_ENV: &str = "DYLD_INSERT_LIBRARIES";

pub fn library_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "lampas_metal.dll"
    } else if cfg!(target_os = "macos") {
        "liblampas_metal.dylib"
    } else {
        "liblampas_metal.so"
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
        let _ = (command, executable_dir);
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct ValidationReport {
    pub messages: Vec<String>,
    pub errors: usize,
}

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

#[cfg(target_os = "macos")]
pub fn replay(
    capture: &file::Capture,
    frame: u32,
    compare: bool,
    validate: bool,
    target: Option<ObjectId>,
) -> Result<ReplayOutput, file::Error> {
    runtime::replay(capture, frame, compare, validate, target)
}

#[cfg(not(target_os = "macos"))]
pub fn replay(
    _capture: &file::Capture,
    _frame: u32,
    _compare: bool,
    _validate: bool,
    _target: Option<ObjectId>,
) -> Result<ReplayOutput, file::Error> {
    Err(file::Error::Metal(
        "Metal replay is only available on macOS".to_owned(),
    ))
}
