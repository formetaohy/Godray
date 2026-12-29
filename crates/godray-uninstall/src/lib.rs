use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use thiserror::Error;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub dry_run: bool,
    pub yes: bool,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("no godray install directory is available")]
    MissingInstallDirectory,
    #[error("executable has no parent directory")]
    MissingExecutableDirectory,
    #[error(
        "{executable} is not inside the godray install directory {install_dir}; remove it with the tool that installed it, such as cargo uninstall godray"
    )]
    NotInstalled {
        executable: PathBuf,
        install_dir: PathBuf,
    },
    #[error("stdin is not a terminal; pass --yes to uninstall godray")]
    ConfirmationRequired,
    #[cfg(unix)]
    #[error("no home directory is available")]
    MissingHomeDirectory,
    #[cfg(unix)]
    #[error("wrapper {path} was not created by the godray installer; remove it manually")]
    UnexpectedWrapper { path: PathBuf },
    #[cfg(windows)]
    #[error("cannot update user PATH: {0}")]
    Registry(String),
}

pub fn run(options: Options) -> Result<String, Error> {
    let executable = std::env::current_exe()?;
    let install_dir = godray_environment::root_directory().ok_or(Error::MissingInstallDirectory)?;
    verify_installation(&executable, &install_dir)?;
    #[cfg(unix)]
    {
        unix::run(&install_dir, options)
    }
    #[cfg(windows)]
    {
        windows::run(&install_dir, options)
    }
}

pub fn cleanup(directory: &Path, parent: u32) -> Result<(), Error> {
    #[cfg(unix)]
    {
        let _ = parent;
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
    #[cfg(windows)]
    {
        windows::cleanup(directory, parent)
    }
}

fn verify_installation(executable: &Path, install_dir: &Path) -> Result<(), Error> {
    let not_installed = || Error::NotInstalled {
        executable: executable.to_path_buf(),
        install_dir: install_dir.to_path_buf(),
    };
    if !install_dir.is_dir() {
        return Err(not_installed());
    }
    let install = std::fs::canonicalize(install_dir)?;
    let canonical_executable = std::fs::canonicalize(executable)?;
    let Some(parent) = canonical_executable.parent() else {
        return Err(Error::MissingExecutableDirectory);
    };
    if !same_path(parent, &install) {
        return Err(not_installed());
    }
    Ok(())
}

#[cfg(windows)]
fn same_path(left: &Path, right: &Path) -> bool {
    left.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
}

#[cfg(unix)]
fn same_path(left: &Path, right: &Path) -> bool {
    left == right
}

pub(crate) fn confirm(install_dir: &Path) -> Result<bool, Error> {
    if !io::stdin().is_terminal() {
        return Err(Error::ConfirmationRequired);
    }
    eprint!(
        "uninstall godray {} from {}? [y/N] ",
        env!("CARGO_PKG_VERSION"),
        install_dir.display()
    );
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

pub(crate) fn external_state_file(install_dir: &Path) -> Option<PathBuf> {
    let path = godray_update::state_file()?;
    (path.is_file() && !path.starts_with(install_dir)).then_some(path)
}

pub(crate) fn remove_state_file(path: &Path) -> Result<(), Error> {
    std::fs::remove_file(path)?;
    if let Some(parent) = path.parent().filter(|parent| {
        parent
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("godray"))
    }) {
        match std::fs::remove_dir(parent) {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::NotFound
                ) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

pub(crate) fn success_line(install_dir: &Path) -> String {
    format!(
        "uninstalled godray {} from {}\n",
        env!("CARGO_PKG_VERSION"),
        install_dir.display()
    )
}

pub(crate) fn plan_header(install_dir: &Path) -> String {
    format!(
        "uninstall godray {} from {}\n",
        env!("CARGO_PKG_VERSION"),
        install_dir.display()
    )
}
