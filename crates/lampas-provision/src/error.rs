use std::io;
use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Environment(#[from] lampas_environment::Error),
    #[error("download {url} failed: {message}")]
    Http { url: String, message: String },
    #[error(
        "{component} download size mismatch for {url}: expected {expected} byte(s), got {actual}"
    )]
    Size {
        component: &'static str,
        url: String,
        expected: u64,
        actual: u64,
    },
    #[error("{component} download checksum mismatch: expected {expected}, got {actual}")]
    Checksum {
        component: &'static str,
        expected: String,
        actual: String,
    },
    #[error("archive error: {0}")]
    Archive(#[from] zip::result::ZipError),
    #[error("archive has no entry {0}")]
    MissingArchiveEntry(String),
    #[error("archive entry {0} is invalid")]
    InvalidArchiveEntry(String),
    #[error("archive contains symlink {0}, which is unsupported on this host")]
    UnsupportedSymlink(String),
    #[error("component {0} is not supported on this host")]
    UnsupportedComponent(&'static str),
    #[error("host {os}/{arch} has no {component} environment archive")]
    UnsupportedHost {
        component: &'static str,
        os: &'static str,
        arch: &'static str,
    },
    #[error("{component} installation at {path} is incomplete: missing {missing}")]
    IncompleteInstallation {
        component: &'static str,
        path: PathBuf,
        missing: &'static str,
    },
    #[error("invalid Android NDK installation at {path}: {message}")]
    InvalidNdk { path: PathBuf, message: String },
    #[error("installation directory {0} has no parent")]
    MissingInstallParent(PathBuf),
}
