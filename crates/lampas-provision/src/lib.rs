mod archive;
mod error;
mod probe;
mod spec;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lampas_environment::{Component, Configuration, Entry};

pub use crate::error::Error;
pub use crate::spec::{ADB_VERSION, D3D12_VERSION, DXC_VERSION, NDK_VERSION};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Current,
    Configured,
    Installed,
}

impl Status {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Configured => "configured",
            Self::Installed => "installed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub component: Component,
    pub status: Status,
    pub path: PathBuf,
}

pub fn supported_components() -> Vec<Component> {
    [
        Component::Adb,
        Component::Ndk,
        Component::D3d12,
        Component::Dxc,
    ]
    .into_iter()
    .filter(|component| component.supported())
    .collect()
}

pub fn initialize(root: &Path, components: &[Component]) -> Result<Vec<Outcome>, Error> {
    let mut configuration = Configuration::load(root)?;
    let mut outcomes = Vec::with_capacity(components.len());
    for &component in components {
        outcomes.push(initialize_component_with(
            root,
            &mut configuration,
            component,
        )?);
    }
    Ok(outcomes)
}

pub fn initialize_component(root: &Path, component: Component) -> Result<Outcome, Error> {
    let mut configuration = Configuration::load(root)?;
    initialize_component_with(root, &mut configuration, component)
}

fn initialize_component_with(
    root: &Path,
    configuration: &mut Configuration,
    component: Component,
) -> Result<Outcome, Error> {
    if !component.supported() {
        return Err(Error::UnsupportedComponent(component.name()));
    }
    let spec = spec::spec(component)?;
    if let Some(entry) = configuration.entry(component)
        && probe::configured_valid(component, entry)
    {
        return Ok(Outcome {
            component,
            status: Status::Current,
            path: entry.path.clone(),
        });
    }
    if probe::managed_valid(root, component) {
        let path = lampas_environment::component_path(root, component);
        configuration.set(
            component,
            Entry {
                path: path.clone(),
                version: Some(spec.version.to_owned()),
            },
        );
        configuration.save(root)?;
        return Ok(Outcome {
            component,
            status: Status::Configured,
            path,
        });
    }
    if let Some(path) = probe::system_path(component) {
        let version = if component == Component::Ndk {
            probe::ndk_revision(&path)
        } else {
            None
        };
        configuration.set(
            component,
            Entry {
                path: path.clone(),
                version,
            },
        );
        configuration.save(root)?;
        return Ok(Outcome {
            component,
            status: Status::Configured,
            path,
        });
    }
    let path = install(root, component, &spec)?;
    configuration.set(
        component,
        Entry {
            path: path.clone(),
            version: Some(spec.version.to_owned()),
        },
    );
    configuration.save(root)?;
    Ok(Outcome {
        component,
        status: Status::Installed,
        path,
    })
}

fn install(root: &Path, component: Component, spec: &spec::Spec) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(root)?;
    let temporary = TempDirectory::create(root)?;
    let archive_path = temporary.path().join("archive");
    eprintln!("download {} {}", component.name(), spec.url);
    archive::download(spec.url, &archive_path)?;
    archive::verify(&archive_path, component.name(), spec)?;
    let staging = temporary.path().join("content");
    archive::extract(&archive_path, &staging, spec.layout)?;
    probe::validate_installed_tree(component, &staging, spec.version)?;
    let target = lampas_environment::component_directory(root, component);
    archive::replace_directory(&staging, &target)?;
    Ok(lampas_environment::component_path(root, component))
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn create(root: &Path) -> Result<Self, Error> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = root.join(format!(".staging-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "lampas-provision-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn managed_adb_is_configured_without_downloading() {
        let root = scratch("managed-adb");
        let adb = lampas_environment::component_path(&root, Component::Adb);
        std::fs::create_dir_all(adb.parent().unwrap()).unwrap();
        std::fs::write(&adb, b"adb").unwrap();
        let outcome = initialize_component(&root, Component::Adb).unwrap();
        assert_eq!(outcome.status, Status::Configured);
        assert_eq!(outcome.path, adb);
        let configuration = Configuration::load(&root).unwrap();
        assert_eq!(
            configuration.adb.as_ref().map(|entry| &entry.path),
            Some(&adb)
        );
        let again = initialize_component(&root, Component::Adb).unwrap();
        assert_eq!(again.status, Status::Current);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn configured_adb_is_kept_as_current() {
        let root = scratch("configured-adb");
        let adb = root.join("custom-adb");
        std::fs::write(&adb, b"adb").unwrap();
        let mut configuration = Configuration::default();
        configuration.set(
            Component::Adb,
            Entry {
                path: adb.clone(),
                version: None,
            },
        );
        configuration.save(&root).unwrap();
        let outcome = initialize_component(&root, Component::Adb).unwrap();
        assert_eq!(outcome.status, Status::Current);
        assert_eq!(outcome.path, adb);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn managed_ndk_is_configured_when_revision_matches() {
        let root = scratch("managed-ndk");
        let ndk = lampas_environment::component_path(&root, Component::Ndk);
        let prefix = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        };
        let bin = ndk
            .join("toolchains/llvm/prebuilt")
            .join(format!("{prefix}-x86_64"))
            .join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let clang_suffix = if cfg!(windows) { ".cmd" } else { "" };
        let ar_suffix = if cfg!(windows) { ".exe" } else { "" };
        std::fs::write(bin.join(format!("llvm-ar{ar_suffix}")), b"ar").unwrap();
        for triple in ["aarch64-linux-android", "x86_64-linux-android"] {
            std::fs::write(
                bin.join(format!("{triple}26-clang{clang_suffix}")),
                b"clang",
            )
            .unwrap();
        }
        std::fs::write(
            ndk.join("source.properties"),
            format!("Pkg.Revision = {NDK_VERSION}\n"),
        )
        .unwrap();
        let outcome = initialize_component(&root, Component::Ndk).unwrap();
        assert_eq!(outcome.status, Status::Configured);
        assert_eq!(outcome.path, ndk);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(not(windows))]
    #[test]
    fn windows_only_components_are_rejected_elsewhere() {
        let root = scratch("unsupported");
        assert!(matches!(
            initialize_component(&root, Component::D3d12),
            Err(Error::UnsupportedComponent("d3d12"))
        ));
        assert!(matches!(
            initialize_component(&root, Component::Dxc),
            Err(Error::UnsupportedComponent("dxc"))
        ));
        let _ = std::fs::remove_dir_all(root);
    }
}
