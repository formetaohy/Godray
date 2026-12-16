use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use thiserror::Error;

pub const LAYER_NAME: &str = "VK_LAYER_LAMPAS_capture";
pub const LAYER_DESCRIPTION: &str = "Lampas frame capture layer";
pub const LAYER_MANIFEST_FILE: &str = "VkLayer_LAMPAS_capture.json";
pub const LAYER_MANIFEST_VERSION: &str = "1.2.2";
pub const LAYER_API_VERSION: &str = "1.4.328";
pub const LAYER_IMPLEMENTATION_VERSION: &str = "1";

pub const LAYER_LIBRARY_ENV: &str = "LAMPAS_LAYER_LIBRARY";
pub const CAPTURE_ACTIVE_ENV: &str = "LAMPAS_CAPTURE";
pub const CAPTURE_PATH_ENV: &str = "LAMPAS_CAPTURE_PATH";
pub const CAPTURE_FRAME_ENV: &str = "LAMPAS_CAPTURE_FRAME";
pub const CAPTURE_APP_ENV: &str = "LAMPAS_CAPTURE_APP";
pub use lampas_format::CAPTURE_MAX_BYTES_ENV;

pub const ANDROID_ACTIVE_PROPERTY: &str = "debug.lampas.capture";
pub const ANDROID_PATH_PROPERTY: &str = "debug.lampas.capture_path";
pub const ANDROID_FRAME_PROPERTY: &str = "debug.lampas.capture_frames";
pub const ANDROID_MAX_BYTES_PROPERTY: &str = "debug.lampas.capture_max_bytes";
pub const ANDROID_APP_PROPERTY: &str = "debug.lampas.capture_app";
pub const ANDROID_PROCESS_PROPERTY: &str = "debug.lampas.capture_process";
pub const ANDROID_CAPTURE_RELATIVE_PATH: &str = "cache/lampas.lcap";
pub const ANDROID_LAYER_FILE_NAME: &str = "libVkLayer_LAMPAS_capture.so";

pub const CAPTURE_FAILURE_SUFFIX: &str = ".failure";

pub fn failure_path(destination: &Path) -> PathBuf {
    let mut path = destination.as_os_str().to_owned();
    path.push(CAPTURE_FAILURE_SUFFIX);
    PathBuf::from(path)
}

fn failure_temporary(destination: &Path) -> PathBuf {
    let mut path = failure_path(destination).into_os_string();
    path.push(".part");
    PathBuf::from(path)
}

pub fn publish_failure(destination: &Path, message: &str) -> Result<(), Error> {
    let path = failure_path(destination);
    let temporary = failure_temporary(destination);
    std::fs::write(&temporary, message)?;
    match std::fs::rename(&temporary, &path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&path);
            match std::fs::rename(&temporary, &path) {
                Ok(()) => Ok(()),
                Err(error) => {
                    let _ = std::fs::remove_file(&temporary);
                    Err(error.into())
                }
            }
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error.into())
        }
    }
}

pub fn read_failure(destination: &Path) -> Result<Option<String>, Error> {
    let path = failure_path(destination);
    match std::fs::read_to_string(&path) {
        Ok(message) => {
            let message = message.trim_end();
            if message.is_empty() {
                Ok(None)
            } else {
                Ok(Some(message.to_owned()))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn clear_failure(destination: &Path) {
    let _ = std::fs::remove_file(failure_path(destination));
    let _ = std::fs::remove_file(failure_temporary(destination));
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("io failure: {0}")]
    Io(#[from] std::io::Error),
    #[error("layer library {0} does not exist")]
    MissingLibrary(PathBuf),
    #[error("layer library search found no {0} next to the executable and no {1} override")]
    NoLibrary(String, &'static str),
    #[error("capture frame must be a positive integer, got {0:?}")]
    InvalidFrame(String),
    #[error("capture size limit must be a positive byte count, got {0:?}")]
    InvalidMaxBytes(String),
    #[error("capture path must not be empty")]
    EmptyPath,
}

pub fn library_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "lampas_capture.dll"
    } else if cfg!(target_os = "macos") {
        "liblampas_capture.dylib"
    } else {
        "liblampas_capture.so"
    }
}

fn list_separator() -> char {
    if cfg!(windows) { ';' } else { ':' }
}

fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            other => escaped.push(other),
        }
    }
    escaped
}

pub fn manifest_text(library: &Path) -> String {
    let library = escape(&library.display().to_string());
    let arch = if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    };
    let mut text = String::new();
    text.push_str("{\n");
    let _ = writeln!(
        text,
        "  \"file_format_version\": \"{LAYER_MANIFEST_VERSION}\","
    );
    text.push_str("  \"layer\": {\n");
    let _ = writeln!(text, "    \"name\": \"{LAYER_NAME}\",");
    text.push_str("    \"type\": \"GLOBAL\",\n");
    let _ = writeln!(text, "    \"library_path\": \"{library}\",");
    let _ = writeln!(text, "    \"library_arch\": \"{arch}\",");
    let _ = writeln!(text, "    \"api_version\": \"{LAYER_API_VERSION}\",");
    let _ = writeln!(
        text,
        "    \"implementation_version\": \"{LAYER_IMPLEMENTATION_VERSION}\","
    );
    let _ = writeln!(text, "    \"description\": \"{LAYER_DESCRIPTION}\"");
    text.push_str("  }\n");
    text.push_str("}\n");
    text
}

pub fn resolve_library(executable_dir: &Path) -> Result<PathBuf, Error> {
    if let Some(configured) = std::env::var_os(LAYER_LIBRARY_ENV) {
        let path = PathBuf::from(configured);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(Error::MissingLibrary(path))
        };
    }
    let candidate = executable_dir.join(library_file_name());
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err(Error::NoLibrary(
        library_file_name().to_owned(),
        LAYER_LIBRARY_ENV,
    ))
}

pub fn write_manifest(directory: &Path, library: &Path) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(directory)?;
    let path = directory.join(LAYER_MANIFEST_FILE);
    let text = manifest_text(library);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&path, text)?;
    }
    Ok(path)
}

#[derive(Clone, Debug)]
pub struct CaptureRequest {
    pub path: PathBuf,
    pub first_frame: u32,
    pub last_frame: u32,
    pub max_bytes: Option<u64>,
}

impl CaptureRequest {
    pub fn new(
        path: PathBuf,
        first_frame: u32,
        last_frame: u32,
        max_bytes: Option<u64>,
    ) -> Result<Self, Error> {
        if path.as_os_str().is_empty() {
            return Err(Error::EmptyPath);
        }
        if first_frame == 0 || last_frame < first_frame {
            return Err(Error::InvalidFrame(format!("{first_frame}..{last_frame}")));
        }
        if max_bytes == Some(0) {
            return Err(Error::InvalidMaxBytes("0".to_owned()));
        }
        Ok(Self {
            path,
            first_frame,
            last_frame,
            max_bytes,
        })
    }

    pub fn frames(&self, frame: u32) -> bool {
        (self.first_frame..=self.last_frame).contains(&frame)
    }

    pub fn from_environment() -> Result<Option<Self>, Error> {
        if lampas_control::control_directory().is_some() {
            return Ok(None);
        }
        let active = configuration_value(CAPTURE_ACTIVE_ENV, ANDROID_ACTIVE_PROPERTY);
        let app = configuration_value(CAPTURE_APP_ENV, ANDROID_APP_PROPERTY);
        let process = android_property(ANDROID_PROCESS_PROPERTY);
        let current = android_process_name();
        let default_path = app
            .as_deref()
            .and_then(OsStr::to_str)
            .map(|package| android_capture_path(android_uid(), package));
        resolve_request(
            active,
            configuration_value(CAPTURE_PATH_ENV, ANDROID_PATH_PROPERTY),
            configuration_value(CAPTURE_FRAME_ENV, ANDROID_FRAME_PROPERTY),
            configuration_value(CAPTURE_MAX_BYTES_ENV, ANDROID_MAX_BYTES_PROPERTY),
            app,
            process,
            current.as_deref(),
            default_path,
        )
    }

    pub fn environment(&self, layer_directory: &Path) -> Vec<(OsString, OsString)> {
        let mut environment = layer_environment(layer_directory);
        environment.push((OsString::from(CAPTURE_ACTIVE_ENV), OsString::from("1")));
        environment.push((
            OsString::from(CAPTURE_PATH_ENV),
            self.path.as_os_str().to_owned(),
        ));
        environment.push((
            OsString::from(CAPTURE_FRAME_ENV),
            OsString::from(format!("{}..{}", self.first_frame, self.last_frame)),
        ));
        if let Some(max_bytes) = self.max_bytes {
            environment.push((
                OsString::from(CAPTURE_MAX_BYTES_ENV),
                OsString::from(max_bytes.to_string()),
            ));
        }
        environment
    }
}

pub fn live_environment(
    layer_directory: &Path,
    control_directory: &Path,
) -> Vec<(OsString, OsString)> {
    let mut environment = layer_environment(layer_directory);
    environment.push((OsString::from(CAPTURE_ACTIVE_ENV), OsString::from("1")));
    environment.push((
        OsString::from(lampas_control::CONTROL_DIRECTORY_ENV),
        control_directory.as_os_str().to_owned(),
    ));
    environment
}

fn layer_environment(layer_directory: &Path) -> Vec<(OsString, OsString)> {
    let mut environment = Vec::new();
    match std::env::var_os("VK_LAYER_PATH") {
        Some(existing) => environment.push((
            OsString::from("VK_LAYER_PATH"),
            prepend_path(&existing, layer_directory),
        )),
        None => {
            let existing = std::env::var_os("VK_ADD_LAYER_PATH");
            environment.push((
                OsString::from("VK_ADD_LAYER_PATH"),
                prepend_path(existing.as_deref().unwrap_or_default(), layer_directory),
            ));
        }
    }
    let layers = match std::env::var_os("VK_INSTANCE_LAYERS") {
        Some(existing) if !existing.is_empty() => {
            let mut value = OsString::from(LAYER_NAME);
            value.push(list_separator().to_string());
            value.push(existing);
            value
        }
        _ => OsString::from(LAYER_NAME),
    };
    environment.push((OsString::from("VK_INSTANCE_LAYERS"), layers));
    environment
}

pub fn parse_frame_range(value: &str) -> Option<(u32, u32)> {
    if let Some((start, end)) = value.split_once("..") {
        let start = start.trim().parse::<u32>().ok()?;
        let end = end.trim().parse::<u32>().ok()?;
        return Some((start, end));
    }
    let single = value.trim().parse::<u32>().ok()?;
    Some((single, single))
}

fn configuration_value(environment: &str, property: &str) -> Option<OsString> {
    std::env::var_os(environment).or_else(|| android_property(property))
}

fn resolve_request(
    active: Option<OsString>,
    path: Option<OsString>,
    frame: Option<OsString>,
    max_bytes: Option<OsString>,
    app: Option<OsString>,
    process: Option<OsString>,
    current_process: Option<&str>,
    default_path: Option<PathBuf>,
) -> Result<Option<CaptureRequest>, Error> {
    if active.as_deref() != Some(OsStr::new("1")) {
        return Ok(None);
    }
    let app = app.as_deref().and_then(OsStr::to_str);
    let process = process.as_deref().and_then(OsStr::to_str);
    if let Some(app) = app
        && let Some(current) = current_process
        && !process_matches(current, app, process)
    {
        return Ok(None);
    }
    let path = match path {
        Some(path) => PathBuf::from(path),
        None => default_path
            .ok_or_else(|| Error::Io(std::io::Error::other("capture path is not configured")))?,
    };
    let (first_frame, last_frame) = match frame {
        None => (1, 1),
        Some(value) => {
            let text = value
                .to_str()
                .ok_or_else(|| Error::InvalidFrame(format!("{value:?}")))?;
            parse_frame_range(text).ok_or_else(|| Error::InvalidFrame(text.to_owned()))?
        }
    };
    let max_bytes = match max_bytes {
        None => None,
        Some(value) => {
            let text = value
                .to_str()
                .ok_or_else(|| Error::InvalidMaxBytes(format!("{value:?}")))?;
            Some(
                text.parse()
                    .map_err(|_| Error::InvalidMaxBytes(text.to_owned()))?,
            )
        }
    };
    CaptureRequest::new(path, first_frame, last_frame, max_bytes).map(Some)
}

fn process_matches(current: &str, app: &str, process: Option<&str>) -> bool {
    let app_match = current == app
        || current
            .strip_prefix(app)
            .is_some_and(|rest| rest.starts_with(':'));
    if !app_match {
        return false;
    }
    process.is_none_or(|process| {
        current == process
            || current
                .strip_prefix(process)
                .is_some_and(|rest| rest.starts_with(':'))
    })
}

pub fn android_capture_path(uid: u32, package: &str) -> PathBuf {
    PathBuf::from(format!(
        "/data/user/{}/{package}/{ANDROID_CAPTURE_RELATIVE_PATH}",
        uid / 100_000
    ))
}

#[cfg(target_os = "android")]
unsafe extern "C" {
    fn __system_property_get(
        name: *const std::ffi::c_char,
        value: *mut std::ffi::c_char,
    ) -> std::ffi::c_int;
}

#[cfg(target_os = "android")]
fn android_property(name: &str) -> Option<OsString> {
    use std::ffi::{CString, c_char};
    use std::os::unix::ffi::OsStringExt;

    let name = CString::new(name).ok()?;
    let mut value = [0u8; 92];
    let length =
        unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr().cast::<c_char>()) };
    if length <= 0 {
        return None;
    }
    let length = usize::try_from(length).ok()?.min(value.len());
    let bytes = &value[..length];
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if bytes.is_empty() {
        return None;
    }
    Some(OsString::from_vec(bytes.to_vec()))
}

#[cfg(not(target_os = "android"))]
fn android_property(_name: &str) -> Option<OsString> {
    None
}

#[cfg(target_os = "android")]
fn android_process_name() -> Option<String> {
    let bytes = std::fs::read("/proc/self/cmdline").ok()?;
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    if end == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

#[cfg(not(target_os = "android"))]
fn android_process_name() -> Option<String> {
    None
}

#[cfg(target_os = "android")]
fn android_uid() -> u32 {
    unsafe { libc::getuid() }
}

#[cfg(not(target_os = "android"))]
fn android_uid() -> u32 {
    0
}

fn prepend_path(existing: &OsStr, directory: &Path) -> OsString {
    let mut value = directory.as_os_str().to_owned();
    if !existing.is_empty() {
        value.push(list_separator().to_string());
        value.push(existing);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_properties_resolve_requests_only_for_the_target_process() {
        let path = "/data/user/0/com.example.app/cache/lampas.lcap";
        let request = resolve_request(
            Some(OsString::from("1")),
            None,
            Some(OsString::from("2..4")),
            Some(OsString::from("4096")),
            Some(OsString::from("com.example.app")),
            None,
            Some("com.example.app:render"),
            Some(PathBuf::from(path)),
        )
        .unwrap()
        .expect("target process captures");
        assert_eq!(request.path, PathBuf::from(path));
        assert_eq!(request.first_frame, 2);
        assert_eq!(request.last_frame, 4);
        assert_eq!(request.max_bytes, Some(4096));
        assert!(request.frames(3));
        assert!(!request.frames(5));

        assert!(
            resolve_request(
                Some(OsString::from("1")),
                None,
                None,
                None,
                Some(OsString::from("com.example.app")),
                Some(OsString::from("com.example.app:render")),
                Some("com.example.app:render"),
                Some(PathBuf::from(path)),
            )
            .unwrap()
            .is_some()
        );
        assert!(
            resolve_request(
                Some(OsString::from("1")),
                None,
                None,
                None,
                Some(OsString::from("com.example.app")),
                Some(OsString::from("com.example.app:audio")),
                Some("com.example.app:render"),
                Some(PathBuf::from(path)),
            )
            .unwrap()
            .is_none()
        );
        assert!(
            resolve_request(
                Some(OsString::from("1")),
                None,
                None,
                None,
                Some(OsString::from("com.example.app")),
                None,
                Some("com.example.app.other"),
                Some(PathBuf::from(path)),
            )
            .unwrap()
            .is_none()
        );
        assert!(
            resolve_request(
                Some(OsString::from("0")),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap()
            .is_none()
        );
        assert!(matches!(
            resolve_request(
                Some(OsString::from("1")),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            Err(Error::Io(_))
        ));
        assert!(matches!(
            resolve_request(
                Some(OsString::from("1")),
                Some(OsString::from(path)),
                Some(OsString::from("zero")),
                None,
                None,
                None,
                None,
                None,
            ),
            Err(Error::InvalidFrame(_))
        ));
        assert_eq!(
            android_capture_path(1_010_123, "com.example.app"),
            PathBuf::from("/data/user/10/com.example.app/cache/lampas.lcap")
        );
    }
}
