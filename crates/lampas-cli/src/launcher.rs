use std::path::{Path, PathBuf};
use std::process::Command;

use lampas_format::{CaptureReader, Verification};

use crate::Error;

pub(crate) fn confirm_capture(path: &Path) -> Result<(), Error> {
    verify_capture(path)?;
    Ok(())
}

pub(crate) fn verify_capture(path: &Path) -> Result<(), lampas_format::Error> {
    let mut reader = CaptureReader::open(path, Verification::Complete)?;
    while reader.next_metadata_chunk()?.is_some() {}
    Ok(())
}

pub(crate) fn executable_directory() -> Result<PathBuf, Error> {
    let executable = std::env::current_exe()?;
    executable
        .parent()
        .map(Path::to_path_buf)
        .ok_or(Error::MissingExecutableDirectory)
}

pub(crate) fn absolute(path: &Path) -> Result<PathBuf, Error> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    Ok(std::env::current_dir()?.join(path))
}

pub(crate) fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub(crate) fn direct3d_library(executable_dir: &Path) -> Result<Option<PathBuf>, Error> {
    if let Some(configured) = std::env::var_os(lampas_direct3d::LIBRARY_ENV) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Ok(Some(path));
        }
        return Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
            format!(
                "Direct3D capture library override does not exist: {}",
                path.display()
            ),
        )));
    }
    let candidate = executable_dir.join(lampas_direct3d::library_file_name());
    Ok(candidate.is_file().then_some(candidate))
}

#[cfg(windows)]
pub(crate) fn spawn_captured(
    command: &mut Command,
    library: Option<&Path>,
) -> Result<std::process::Child, (String, std::io::Error)> {
    let program = command.get_program().to_string_lossy().into_owned();
    match library {
        Some(library) => lampas_direct3d::windows::spawn_captured(command, library)
            .map_err(|error| (program, std::io::Error::other(error.to_string()))),
        None => command.spawn().map_err(|error| (program, error)),
    }
}

#[cfg(not(windows))]
pub(crate) fn spawn_captured(
    command: &mut Command,
    _library: Option<&Path>,
) -> Result<std::process::Child, (String, std::io::Error)> {
    let program = command.get_program().to_string_lossy().into_owned();
    command.spawn().map_err(|error| (program, error))
}
