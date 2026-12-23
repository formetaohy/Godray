use std::fs;
use std::path::{Path, PathBuf};

use godray_environment::{Component, Entry};

use crate::Error;
use crate::spec::{DXC_VERSION, NDK_VERSION};

pub const MINIMUM_NDK_REVISION: (u64, u64, u64) = (27, 0, 0);

fn version_tuple(version: &str) -> Option<(u64, u64, u64, u64)> {
    let mut parts = version.split('.');
    let first = parts.next()?.parse().ok()?;
    let second = parts.next()?.parse().ok()?;
    let third = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let fourth = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    Some((first, second, third, fourth))
}

#[cfg(windows)]
fn dxc_file_version(path: &Path) -> Option<(u64, u64, u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(wide.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let mut pointer: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut length = 0u32;
    let root: Vec<u16> = "\\".encode_utf16().chain([0]).collect();
    if unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            root.as_ptr(),
            &mut pointer,
            &mut length,
        )
    } == 0
        || pointer.is_null()
        || length < 16
    {
        return None;
    }
    let fields = pointer.cast::<u32>();
    if unsafe { *fields } != 0xFEEF_04BD {
        return None;
    }
    let ms = unsafe { *fields.add(2) };
    let ls = unsafe { *fields.add(3) };
    Some((
        u64::from(ms >> 16),
        u64::from(ms & 0xffff),
        u64::from(ls >> 16),
        u64::from(ls & 0xffff),
    ))
}

#[cfg(not(windows))]
fn dxc_file_version(_path: &Path) -> Option<(u64, u64, u64, u64)> {
    None
}

fn dxc_version_supported(path: &Path) -> bool {
    let Some(required) = version_tuple(DXC_VERSION) else {
        return true;
    };
    dxc_file_version(path).is_none_or(|version| version >= required)
}

pub fn ndk_revision(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path.join("source.properties")).ok()?;
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "Pkg.Revision").then(|| value.trim().to_owned())
    })
}

fn revision_key(revision: &str) -> Option<(u64, u64, u64)> {
    let mut parts = revision.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let micro = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    Some((major, minor, micro))
}

fn prebuilt_prefix() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

fn ndk_layout_valid(path: &Path) -> Result<String, String> {
    if !path.is_dir() {
        return Err("path is not a directory".to_owned());
    }
    let revision =
        ndk_revision(path).ok_or_else(|| "source.properties is missing Pkg.Revision".to_owned())?;
    let key = revision_key(&revision)
        .ok_or_else(|| format!("revision {revision} is not a version number"))?;
    if key < MINIMUM_NDK_REVISION {
        return Err(format!(
            "revision {revision} is older than {}.{}.{}",
            MINIMUM_NDK_REVISION.0, MINIMUM_NDK_REVISION.1, MINIMUM_NDK_REVISION.2
        ));
    }
    let prebuilt = path.join("toolchains").join("llvm").join("prebuilt");
    let entries = fs::read_dir(&prebuilt)
        .map_err(|error| format!("cannot read prebuilt toolchains: {error}"))?;
    let prefix = prebuilt_prefix();
    let directory = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
        })
        .ok_or_else(|| format!("no {prefix} LLVM toolchain is present"))?;
    let bin = directory.join("bin");
    let clang_suffix = if cfg!(windows) { ".cmd" } else { "" };
    let ar_suffix = if cfg!(windows) { ".exe" } else { "" };
    let ar = bin.join(format!("llvm-ar{ar_suffix}"));
    if !ar.is_file() {
        return Err(format!("missing NDK archiver {}", ar.display()));
    }
    for triple in ["aarch64-linux-android", "x86_64-linux-android"] {
        let clang = bin.join(format!("{triple}26-clang{clang_suffix}"));
        if !clang.is_file() {
            return Err(format!("missing NDK compiler {}", clang.display()));
        }
    }
    Ok(revision)
}

pub fn validate_ndk_tree(path: &Path, version: &str) -> Result<(), String> {
    let revision = ndk_layout_valid(path)?;
    if revision != version {
        return Err(format!("revision {revision} does not match {version}"));
    }
    Ok(())
}

pub fn configured_valid(component: Component, entry: &Entry) -> bool {
    match component {
        Component::Adb => entry.path.is_file(),
        Component::Ndk => ndk_layout_valid(&entry.path).is_ok(),
        Component::D3d12 => entry.path.is_file(),
        Component::Dxc => entry.path.is_file() && dxc_version_supported(&entry.path),
    }
}

pub fn managed_valid(root: &Path, component: Component) -> bool {
    match component {
        Component::Adb => godray_environment::component_path(root, component).is_file(),
        Component::Ndk => validate_ndk_tree(
            &godray_environment::component_path(root, component),
            NDK_VERSION,
        )
        .is_ok(),
        Component::D3d12 => {
            let directory = godray_environment::component_directory(root, component);
            directory.join("D3D12Core.dll").is_file()
                && directory.join("d3d12SDKLayers.dll").is_file()
        }
        Component::Dxc => {
            let directory = godray_environment::component_directory(root, component);
            directory.join("dxcompiler.dll").is_file()
                && directory.join("dxil.dll").is_file()
                && dxc_version_supported(&directory.join("dxcompiler.dll"))
        }
    }
}

pub fn validate_installed_tree(
    component: Component,
    root: &Path,
    version: &str,
) -> Result<(), Error> {
    match component {
        Component::Adb => {
            let name = component
                .file_name()
                .expect("adb carries an executable file name");
            let path = root.join(name);
            if !path.is_file() {
                return Err(Error::IncompleteInstallation {
                    component: component.name(),
                    path: root.to_path_buf(),
                    missing: name,
                });
            }
            ensure_executable(&path)?;
        }
        Component::Ndk => {
            validate_ndk_tree(root, version).map_err(|message| Error::InvalidNdk {
                path: root.to_path_buf(),
                message,
            })?;
        }
        Component::D3d12 => {
            for name in ["D3D12Core.dll", "d3d12SDKLayers.dll"] {
                if !root.join(name).is_file() {
                    return Err(Error::IncompleteInstallation {
                        component: component.name(),
                        path: root.to_path_buf(),
                        missing: name,
                    });
                }
            }
        }
        Component::Dxc => {
            for name in ["dxcompiler.dll", "dxil.dll", "dxc.exe"] {
                if !root.join(name).is_file() {
                    return Err(Error::IncompleteInstallation {
                        component: component.name(),
                        path: root.to_path_buf(),
                        missing: name,
                    });
                }
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn ensure_executable(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    let mode = path.metadata()?.permissions().mode();
    if mode & 0o111 == 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_executable(_path: &Path) -> Result<(), Error> {
    Ok(())
}

pub fn system_path(component: Component) -> Option<PathBuf> {
    match component {
        Component::Adb => probe_adb(),
        Component::Ndk => probe_ndk(),
        Component::D3d12 => probe_d3d12(),
        Component::Dxc => probe_dxc(),
    }
}

fn env_path(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn probe_adb() -> Option<PathBuf> {
    if let Some(path) = env_path("GODRAY_ADB")
        && path.is_file()
    {
        return Some(path);
    }
    for variable in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(root) = env_path(variable) {
            let candidate = root
                .join("platform-tools")
                .join(Component::Adb.file_name().expect("adb file name"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    godray_environment::find_executable("adb")
}

fn probe_ndk() -> Option<PathBuf> {
    for variable in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT"] {
        if let Some(path) = env_path(variable)
            && ndk_layout_valid(&path).is_ok()
        {
            return Some(path);
        }
    }
    for variable in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(root) = env_path(variable) {
            let ndk_root = root.join("ndk");
            let exact = ndk_root.join(NDK_VERSION);
            if validate_ndk_tree(&exact, NDK_VERSION).is_ok() {
                return Some(exact);
            }
            if let Ok(entries) = fs::read_dir(&ndk_root) {
                let mut candidates = entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.path())
                    .collect::<Vec<_>>();
                candidates.sort_by_key(|path| std::cmp::Reverse(version_key(path)));
                if let Some(path) = candidates
                    .into_iter()
                    .find(|path| ndk_layout_valid(path).is_ok())
                {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn version_key(path: &Path) -> (u64, u64, u64) {
    path.file_name()
        .and_then(|name| revision_key(&name.to_string_lossy()))
        .unwrap_or((0, 0, 0))
}

fn probe_d3d12() -> Option<PathBuf> {
    if let Some(path) = env_path("GODRAY_D3D12_RUNTIME") {
        let candidate = if path.is_dir() {
            path.join("D3D12Core.dll")
        } else {
            path
        };
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?;
    [
        directory.join("D3D12").join("D3D12Core.dll"),
        directory.join("D3D12Core.dll"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn probe_dxc() -> Option<PathBuf> {
    for variable in ["VULKAN_SDK", "VK_SDK_PATH"] {
        if let Some(root) = env_path(variable) {
            let candidate = root.join("Bin").join("dxcompiler.dll");
            if candidate.is_file() && dxc_version_supported(&candidate) {
                return Some(candidate);
            }
        }
    }
    if let Some(candidate) = windows_sdk_dxcompiler()
        && dxc_version_supported(&candidate)
    {
        return Some(candidate);
    }
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join("dxcompiler.dll");
        if candidate.is_file() && dxc_version_supported(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn windows_sdk_dxcompiler() -> Option<PathBuf> {
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(root) = env_path(variable) else {
            continue;
        };
        let bin = root.join("Windows Kits").join("10").join("bin");
        let Ok(entries) = fs::read_dir(&bin) else {
            continue;
        };
        let mut versions = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let parts = name
                    .to_string_lossy()
                    .split('.')
                    .map(str::parse::<u64>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Some((parts, entry.path()))
            })
            .collect::<Vec<_>>();
        versions.sort_by(|left, right| right.0.cmp(&left.0));
        for (_, path) in versions {
            let candidate = path.join("x64").join("dxcompiler.dll");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
