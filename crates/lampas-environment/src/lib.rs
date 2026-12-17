use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DIRECTORY_ENV: &str = "LAMPAS_ENV_DIR";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Component {
    Adb,
    Ndk,
    D3d12,
    Dxc,
}

impl Component {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Adb => "adb",
            Self::Ndk => "ndk",
            Self::D3d12 => "d3d12",
            Self::Dxc => "dxc",
        }
    }

    pub const fn supported(self) -> bool {
        match self {
            Self::Adb | Self::Ndk => true,
            Self::D3d12 | Self::Dxc => cfg!(windows),
        }
    }

    pub const fn directory_name(self) -> &'static str {
        match self {
            Self::Adb => "platform-tools",
            Self::Ndk => "ndk",
            Self::D3d12 => "d3d12",
            Self::Dxc => "dxc",
        }
    }

    pub const fn file_name(self) -> Option<&'static str> {
        match self {
            Self::Adb => Some(adb_file_name()),
            Self::Ndk => None,
            Self::D3d12 => Some("D3D12Core.dll"),
            Self::Dxc => Some("dxcompiler.dll"),
        }
    }
}

const fn adb_file_name() -> &'static str {
    if cfg!(windows) { "adb.exe" } else { "adb" }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Configuration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adb: Option<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ndk: Option<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d3d12: Option<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dxc: Option<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("no environment directory is available; set {DIRECTORY_ENV}")]
    MissingDirectory,
    #[error("environment configuration {path}: {message}")]
    Configuration { path: PathBuf, message: String },
    #[error("cannot encode environment configuration: {0}")]
    Encode(String),
}

pub fn directory() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os(DIRECTORY_ENV)
        && !value.is_empty()
    {
        return Some(PathBuf::from(value));
    }
    #[cfg(windows)]
    {
        if let Some(value) = std::env::var_os("LOCALAPPDATA")
            && !value.is_empty()
        {
            let mut path = PathBuf::from(value);
            path.push("Lampas");
            path.push("env");
            return Some(path);
        }
        if let Some(value) = std::env::var_os("USERPROFILE")
            && !value.is_empty()
        {
            let mut path = PathBuf::from(value);
            for part in ["AppData", "Local", "Lampas", "env"] {
                path.push(part);
            }
            return Some(path);
        }
        None
    }
    #[cfg(not(windows))]
    {
        if let Some(value) = std::env::var_os("XDG_DATA_HOME")
            && !value.is_empty()
        {
            let mut path = PathBuf::from(value);
            path.push("lampas");
            path.push("env");
            return Some(path);
        }
        if let Some(value) = std::env::var_os("HOME")
            && !value.is_empty()
        {
            let mut path = PathBuf::from(value);
            for part in [".local", "share", "lampas", "env"] {
                path.push(part);
            }
            return Some(path);
        }
        None
    }
}

pub fn required_directory() -> Result<PathBuf, Error> {
    directory().ok_or(Error::MissingDirectory)
}

pub fn component_directory(root: &Path, component: Component) -> PathBuf {
    root.join(component.directory_name())
}

pub fn component_path(root: &Path, component: Component) -> PathBuf {
    let directory = component_directory(root, component);
    match component.file_name() {
        Some(file) => directory.join(file),
        None => directory,
    }
}

pub fn find_executable(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        if directory.as_os_str().is_empty() {
            continue;
        }
        let candidate = if cfg!(windows) {
            directory.join(format!("{name}.exe"))
        } else {
            directory.join(name)
        };
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && path
            .metadata()
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

impl Configuration {
    pub fn load(root: &Path) -> Result<Self, Error> {
        let path = root.join("environment.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|error| Error::Configuration {
                path,
                message: error.to_string(),
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, root: &Path) -> Result<(), Error> {
        std::fs::create_dir_all(root)?;
        let text =
            toml::to_string_pretty(self).map_err(|error| Error::Encode(error.to_string()))?;
        write_atomic(&root.join("environment.toml"), text.as_bytes())
    }

    pub fn entry(&self, component: Component) -> Option<&Entry> {
        match component {
            Component::Adb => self.adb.as_ref(),
            Component::Ndk => self.ndk.as_ref(),
            Component::D3d12 => self.d3d12.as_ref(),
            Component::Dxc => self.dxc.as_ref(),
        }
    }

    pub fn entry_mut(&mut self, component: Component) -> &mut Option<Entry> {
        match component {
            Component::Adb => &mut self.adb,
            Component::Ndk => &mut self.ndk,
            Component::D3d12 => &mut self.d3d12,
            Component::Dxc => &mut self.dxc,
        }
    }

    pub fn set(&mut self, component: Component, entry: Entry) {
        *self.entry_mut(component) = Some(entry);
    }
}

pub fn configured_path(component: Component) -> Result<Option<PathBuf>, Error> {
    let Some(root) = directory() else {
        return Ok(None);
    };
    Ok(Configuration::load(&root)?
        .entry(component)
        .map(|entry| entry.path.clone()))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let temporary = path.with_extension(format!("toml.{}.part", std::process::id()));
    std::fs::write(&temporary, bytes)?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        if error.kind() != io::ErrorKind::AlreadyExists
            && error.kind() != io::ErrorKind::PermissionDenied
        {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.into());
        }
        let _ = std::fs::remove_file(path);
        if let Err(error) = std::fs::rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "lampas-environment-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn configuration_round_trips_through_toml() {
        let root = scratch("round-trip");
        let mut configuration = Configuration::default();
        configuration.set(
            Component::Adb,
            Entry {
                path: root.join("platform-tools").join(adb_file_name()),
                version: Some("37.0.3".to_owned()),
            },
        );
        configuration.set(
            Component::Ndk,
            Entry {
                path: root.join("ndk"),
                version: None,
            },
        );
        configuration.save(&root).unwrap();
        let text = std::fs::read_to_string(root.join("environment.toml")).unwrap();
        assert!(text.contains("[adb]"));
        assert!(text.contains("[ndk]"));
        let loaded = Configuration::load(&root).unwrap();
        assert_eq!(
            loaded.entry(Component::Adb),
            configuration.entry(Component::Adb)
        );
        assert_eq!(
            loaded.entry(Component::Ndk),
            configuration.entry(Component::Ndk)
        );
        assert_eq!(loaded.entry(Component::Dxc), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn malformed_configuration_is_rejected() {
        let root = scratch("malformed");
        std::fs::write(root.join("environment.toml"), "[adb\npath = 1").unwrap();
        let error = Configuration::load(&root).expect_err("malformed configuration must fail");
        assert!(error.to_string().contains("environment configuration"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn component_paths_follow_the_managed_layout() {
        let root = Path::new("root");
        assert_eq!(
            component_path(root, Component::Adb),
            root.join("platform-tools").join(adb_file_name())
        );
        assert_eq!(component_path(root, Component::Ndk), root.join("ndk"));
        assert_eq!(
            component_path(root, Component::D3d12),
            root.join("d3d12").join("D3D12Core.dll")
        );
        assert_eq!(
            component_path(root, Component::Dxc),
            root.join("dxc").join("dxcompiler.dll")
        );
    }
}
