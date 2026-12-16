use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use lampas_capture::host::parse_frame_range;
use lampas_capture::{
    CAPTURE_ACTIVE_ENV, CAPTURE_FRAME_ENV, CAPTURE_MAX_BYTES_ENV, CAPTURE_PATH_ENV, CaptureRequest,
    Error, LAYER_API_VERSION, LAYER_DESCRIPTION, LAYER_IMPLEMENTATION_VERSION, LAYER_LIBRARY_ENV,
    LAYER_MANIFEST_FILE, LAYER_MANIFEST_VERSION, LAYER_NAME, clear_failure, failure_path,
    library_file_name, live_environment, manifest_text, publish_failure, read_failure,
    resolve_library, write_manifest,
};

static ENVIRONMENT_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    ENVIRONMENT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn set(key: &str, value: &str) {
    unsafe {
        std::env::set_var(key, value);
    }
}

fn remove(key: &str) {
    unsafe {
        std::env::remove_var(key);
    }
}

fn set_optional(key: &str, value: Option<&str>) {
    match value {
        Some(value) => set(key, value),
        None => remove(key),
    }
}

fn clear_environment() {
    for key in [
        CAPTURE_ACTIVE_ENV,
        CAPTURE_PATH_ENV,
        CAPTURE_FRAME_ENV,
        CAPTURE_MAX_BYTES_ENV,
        LAYER_LIBRARY_ENV,
        "VK_LAYER_PATH",
        "VK_ADD_LAYER_PATH",
        "VK_INSTANCE_LAYERS",
    ] {
        remove(key);
    }
}

fn capture_environment(
    active: Option<&str>,
    path: Option<&str>,
    frame: Option<&str>,
    max_bytes: Option<&str>,
) {
    set_optional(CAPTURE_ACTIVE_ENV, active);
    set_optional(CAPTURE_PATH_ENV, path);
    set_optional(CAPTURE_FRAME_ENV, frame);
    set_optional(CAPTURE_MAX_BYTES_ENV, max_bytes);
}

fn layer_environment(layer: Option<&str>, add: Option<&str>, instance: Option<&str>) {
    set_optional("VK_LAYER_PATH", layer);
    set_optional("VK_ADD_LAYER_PATH", add);
    set_optional("VK_INSTANCE_LAYERS", instance);
}

fn separator() -> char {
    if cfg!(windows) { ';' } else { ':' }
}

fn has_entry(environment: &[(OsString, OsString)], key: &str) -> bool {
    environment.iter().any(|(name, _)| name == key)
}

fn entry(environment: &[(OsString, OsString)], key: &str) -> OsString {
    environment
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| panic!("environment has no {key}"))
}

fn prepended(directory: &Path, existing: &str) -> OsString {
    let mut value = directory.as_os_str().to_owned();
    if !existing.is_empty() {
        value.push(separator().to_string());
        value.push(existing);
    }
    value
}

fn field(text: &str, key: &str) -> String {
    let marker = format!("\"{key}\": \"");
    let start = text.find(&marker).expect("manifest has field") + marker.len();
    let mut value = String::new();
    let mut character = text[start..].chars();
    while let Some(current) = character.next() {
        match current {
            '"' => return value,
            '\\' => {
                let escaped = character.next().expect("escape has target");
                value.push(escaped);
            }
            other => value.push(other),
        }
    }
    panic!("manifest field {key} is unterminated");
}

struct TempDirectory {
    path: PathBuf,
}

impl TempDirectory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("lampas-capture-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn capture_request_environment_parses_and_rejects_invalid_input() {
    let _guard = lock();
    clear_environment();
    let single = CaptureRequest::new(PathBuf::from("capture.lcap"), 4, 4, None).unwrap();
    assert_eq!(single.path, PathBuf::from("capture.lcap"));
    assert!(single.frames(4));
    assert!(!single.frames(3));
    assert!(!single.frames(5));
    let ranged = CaptureRequest::new(PathBuf::from("capture.lcap"), 2, 5, Some(4096)).unwrap();
    assert!(!ranged.frames(0));
    assert!(!ranged.frames(1));
    assert!(ranged.frames(2));
    assert!(ranged.frames(3));
    assert!(ranged.frames(5));
    assert!(!ranged.frames(6));
    assert!(!ranged.frames(u32::MAX));
    assert_eq!(ranged.max_bytes, Some(4096));
    for (first, last) in [(0, 0), (0, 5), (5, 3), (2, 1)] {
        let expected = format!("{first}..{last}");
        assert!(matches!(
            CaptureRequest::new(PathBuf::from("capture.lcap"), first, last, None),
            Err(Error::InvalidFrame(value)) if value == expected
        ));
    }
    assert!(matches!(
        CaptureRequest::new(PathBuf::new(), 1, 1, None),
        Err(Error::EmptyPath)
    ));
    assert!(matches!(
        CaptureRequest::new(PathBuf::from("capture.lcap"), 1, 1, Some(0)),
        Err(Error::InvalidMaxBytes(value)) if value == "0"
    ));

    for (text, expected) in [
        ("7", Some((7, 7))),
        (" 7 ", Some((7, 7))),
        ("1", Some((1, 1))),
        ("3..5", Some((3, 5))),
        ("3 .. 5", Some((3, 5))),
        (" 3..5 ", Some((3, 5))),
        ("0", Some((0, 0))),
        ("5..3", Some((5, 3))),
        ("0..5", Some((0, 5))),
        ("4294967295", Some((u32::MAX, u32::MAX))),
    ] {
        assert_eq!(parse_frame_range(text), expected, "{text:?}");
    }
    for text in [
        "",
        " ",
        "abc",
        "3..x",
        "x..3",
        "..",
        "3..",
        "..3",
        "-",
        "3..5x",
        "-1",
        "-3..5",
        "3..-5",
        "4294967296",
        "3..4294967296",
        "3...5",
        "3....5",
        "3..5..7",
        "3.5",
        "3,5",
        "3:5",
        "3...",
    ] {
        assert_eq!(parse_frame_range(text), None, "{text:?}");
    }

    capture_environment(None, Some("capture.lcap"), Some("3"), None);
    assert!(CaptureRequest::from_environment().unwrap().is_none());
    for active in ["0", "true", "yes", ""] {
        capture_environment(Some(active), Some("capture.lcap"), Some("3"), None);
        assert!(CaptureRequest::from_environment().unwrap().is_none());
    }
    capture_environment(Some("1"), None, None, None);
    assert!(matches!(
        CaptureRequest::from_environment(),
        Err(Error::Io(_))
    ));
    capture_environment(Some("1"), Some(""), Some("3"), None);
    assert!(matches!(
        CaptureRequest::from_environment(),
        Err(Error::EmptyPath)
    ));
    capture_environment(Some("1"), Some("capture.lcap"), None, None);
    let defaulted = CaptureRequest::from_environment().unwrap().unwrap();
    assert_eq!(defaulted.path, PathBuf::from("capture.lcap"));
    assert_eq!((defaulted.first_frame, defaulted.last_frame), (1, 1));
    assert_eq!(defaulted.max_bytes, None);
    capture_environment(Some("1"), Some("capture.lcap"), Some("3"), None);
    let frame = CaptureRequest::from_environment().unwrap().unwrap();
    assert_eq!((frame.first_frame, frame.last_frame), (3, 3));
    capture_environment(Some("1"), Some("capture.lcap"), Some("2..4"), None);
    let range = CaptureRequest::from_environment().unwrap().unwrap();
    assert_eq!((range.first_frame, range.last_frame), (2, 4));
    capture_environment(
        Some("1"),
        Some("capture.lcap"),
        Some("2..4"),
        Some("67108864"),
    );
    assert_eq!(
        CaptureRequest::from_environment()
            .unwrap()
            .unwrap()
            .max_bytes,
        Some(67_108_864)
    );
    for limit in ["many", "", "1.5", "-4"] {
        capture_environment(Some("1"), Some("capture.lcap"), None, Some(limit));
        assert!(matches!(
            CaptureRequest::from_environment(),
            Err(Error::InvalidMaxBytes(value)) if value == limit
        ));
    }
    capture_environment(Some("1"), Some("capture.lcap"), None, Some("0"));
    assert!(matches!(
        CaptureRequest::from_environment(),
        Err(Error::InvalidMaxBytes(value)) if value == "0"
    ));
    for frame in ["abc", "3..x", "", "3..5..7"] {
        capture_environment(Some("1"), Some("capture.lcap"), Some(frame), None);
        assert!(matches!(
            CaptureRequest::from_environment(),
            Err(Error::InvalidFrame(value)) if value == frame
        ));
    }
    capture_environment(Some("1"), Some("capture.lcap"), Some("0"), None);
    assert!(matches!(
        CaptureRequest::from_environment(),
        Err(Error::InvalidFrame(value)) if value == "0..0"
    ));
    capture_environment(Some("1"), Some("capture.lcap"), Some("5..3"), None);
    assert!(matches!(
        CaptureRequest::from_environment(),
        Err(Error::InvalidFrame(value)) if value == "5..3"
    ));
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;

        capture_environment(Some("1"), Some("capture.lcap"), None, None);
        unsafe {
            std::env::set_var(CAPTURE_FRAME_ENV, OsString::from_wide(&[0xD800]));
        }
        assert!(matches!(
            CaptureRequest::from_environment(),
            Err(Error::InvalidFrame(_))
        ));
    }
    clear_environment();
}

#[test]
fn capture_environment_round_trips_and_prepends_layer_path() {
    let _guard = lock();
    clear_environment();
    let directory = Path::new("layer_dir");
    let request = CaptureRequest::new(PathBuf::from("capture.lcap"), 2, 4, None).unwrap();
    let limited = CaptureRequest::new(PathBuf::from("capture.lcap"), 2, 4, Some(1 << 20)).unwrap();

    layer_environment(Some("base"), Some("ignored"), Some("VK_LAYER_other"));
    let environment = request.environment(directory);
    assert!(!has_entry(&environment, "VK_ADD_LAYER_PATH"));
    assert_eq!(
        entry(&environment, "VK_LAYER_PATH"),
        prepended(directory, "base")
    );
    assert_eq!(
        entry(&environment, "VK_INSTANCE_LAYERS"),
        OsString::from(format!("{LAYER_NAME}{}VK_LAYER_other", separator()))
    );
    assert_eq!(entry(&environment, CAPTURE_ACTIVE_ENV), OsString::from("1"));
    assert_eq!(
        entry(&environment, CAPTURE_PATH_ENV),
        OsString::from("capture.lcap")
    );
    assert_eq!(
        entry(&environment, CAPTURE_FRAME_ENV),
        OsString::from("2..4")
    );
    assert!(!has_entry(&environment, CAPTURE_MAX_BYTES_ENV));
    assert_eq!(
        entry(&limited.environment(directory), CAPTURE_MAX_BYTES_ENV),
        OsString::from((1 << 20).to_string())
    );
    let output = limited.environment(directory);
    let live = live_environment(directory, Path::new("control"));
    assert_eq!(entry(&live, CAPTURE_ACTIVE_ENV), OsString::from("1"));
    assert_eq!(
        entry(&live, lampas_control::CONTROL_DIRECTORY_ENV),
        OsString::from("control")
    );
    assert!(!has_entry(&live, CAPTURE_PATH_ENV));
    assert!(!has_entry(&live, CAPTURE_FRAME_ENV));
    assert_eq!(
        entry(&live, "VK_INSTANCE_LAYERS"),
        entry(&output, "VK_INSTANCE_LAYERS")
    );
    capture_environment(
        Some(&entry(&output, CAPTURE_ACTIVE_ENV).to_string_lossy()),
        Some(&entry(&output, CAPTURE_PATH_ENV).to_string_lossy()),
        Some(&entry(&output, CAPTURE_FRAME_ENV).to_string_lossy()),
        Some(&entry(&output, CAPTURE_MAX_BYTES_ENV).to_string_lossy()),
    );
    let round_tripped = CaptureRequest::from_environment().unwrap().unwrap();
    assert_eq!(round_tripped.path, PathBuf::from("capture.lcap"));
    assert_eq!(
        (round_tripped.first_frame, round_tripped.last_frame),
        (2, 4)
    );
    assert_eq!(round_tripped.max_bytes, Some(1 << 20));

    layer_environment(None, Some("addbase"), None);
    let environment = request.environment(directory);
    assert!(!has_entry(&environment, "VK_LAYER_PATH"));
    assert_eq!(
        entry(&environment, "VK_ADD_LAYER_PATH"),
        prepended(directory, "addbase")
    );
    assert_eq!(
        entry(&environment, "VK_INSTANCE_LAYERS"),
        OsString::from(LAYER_NAME)
    );
    layer_environment(None, None, Some(""));
    let environment = request.environment(directory);
    assert_eq!(
        entry(&environment, "VK_ADD_LAYER_PATH"),
        directory.as_os_str().to_owned()
    );
    assert_eq!(
        entry(&environment, "VK_INSTANCE_LAYERS"),
        OsString::from(LAYER_NAME)
    );
    layer_environment(Some(""), Some("addbase"), None);
    let environment = request.environment(directory);
    assert!(!has_entry(&environment, "VK_ADD_LAYER_PATH"));
    assert_eq!(
        entry(&environment, "VK_LAYER_PATH"),
        directory.as_os_str().to_owned()
    );
    layer_environment(None, None, None);
    let single = CaptureRequest::new(PathBuf::from("capture.lcap"), 3, 3, None).unwrap();
    assert_eq!(
        entry(&single.environment(directory), CAPTURE_FRAME_ENV),
        OsString::from("3..3")
    );
    assert_eq!(
        entry(&request.environment(directory), CAPTURE_FRAME_ENV),
        OsString::from("2..4")
    );
    clear_environment();
}

#[test]
fn failure_journal_round_trips_replaces_and_clears() {
    let directory = TempDirectory::new("failure");
    let output = directory.path().join("capture.lcap");
    assert_eq!(read_failure(&output).unwrap(), None);
    assert_eq!(
        failure_path(Path::new("capture.lcap")),
        PathBuf::from("capture.lcap.failure")
    );
    publish_failure(&output, "io: capture output exceeds the 1000 byte limit").unwrap();
    assert_eq!(
        read_failure(&output).unwrap().as_deref(),
        Some("io: capture output exceeds the 1000 byte limit")
    );
    assert!(failure_path(&output).is_file());
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    publish_failure(&output, "first").unwrap();
    publish_failure(&output, "second").unwrap();
    assert_eq!(read_failure(&output).unwrap().as_deref(), Some("second"));
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    clear_failure(&output);
    assert_eq!(read_failure(&output).unwrap(), None);
    assert!(!failure_path(&output).exists());
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    std::fs::write(failure_path(&output), b"").unwrap();
    assert_eq!(read_failure(&output).unwrap(), None);
    clear_failure(&output);
}

#[test]
fn manifest_and_library_resolution_follow_layer_packaging() {
    let _guard = lock();
    clear_environment();
    let library = Path::new("lampas_capture_test_library");
    let text = manifest_text(library);
    assert_eq!(field(&text, "file_format_version"), LAYER_MANIFEST_VERSION);
    assert_eq!(field(&text, "name"), LAYER_NAME);
    assert_eq!(field(&text, "type"), "GLOBAL");
    assert_eq!(field(&text, "library_path"), "lampas_capture_test_library");
    assert_eq!(field(&text, "api_version"), LAYER_API_VERSION);
    assert_eq!(
        field(&text, "implementation_version"),
        LAYER_IMPLEMENTATION_VERSION
    );
    assert_eq!(field(&text, "description"), LAYER_DESCRIPTION);
    let expected_arch = if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    };
    assert_eq!(field(&text, "library_arch"), expected_arch);
    assert!(text.starts_with("{\n"));
    assert!(text.ends_with("}\n"));
    assert_eq!(text.matches('{').count(), 2);
    assert_eq!(text.matches('{').count(), text.matches('}').count());
    assert_eq!(text.matches("\"layer\"").count(), 1);
    let suffix = LAYER_NAME
        .strip_prefix("VK_LAYER_")
        .expect("layer name has vulkan prefix");
    assert_eq!(LAYER_MANIFEST_FILE, format!("VkLayer_{suffix}.json"));
    let escaped = manifest_text(Path::new("a\"b\\c"));
    assert!(escaped.contains("a\\\"b\\\\c"));
    assert_eq!(field(&escaped, "library_path"), "a\"b\\c");

    let root = TempDirectory::new("manifest");
    let directory = root.path().join("nested").join("layer");
    let first = write_manifest(&directory, library).unwrap();
    assert_eq!(first, directory.join(LAYER_MANIFEST_FILE));
    assert_eq!(std::fs::read_to_string(&first).unwrap(), text);
    std::fs::write(&first, "stale").unwrap();
    let second = write_manifest(&directory, library).unwrap();
    assert_eq!(second, first);
    assert_eq!(std::fs::read_to_string(&second).unwrap(), text);
    let third = write_manifest(&directory, library).unwrap();
    assert_eq!(third, first);
    assert_eq!(std::fs::read_to_string(&third).unwrap(), text);

    let expected_name = if cfg!(target_os = "windows") {
        "lampas_capture.dll"
    } else if cfg!(target_os = "macos") {
        "liblampas_capture.dylib"
    } else {
        "liblampas_capture.so"
    };
    assert_eq!(library_file_name(), expected_name);
    assert_eq!(Path::new(library_file_name()).parent(), Some(Path::new("")));

    let resolve_root = TempDirectory::new("resolve");
    let candidate = resolve_root.path().join(library_file_name());
    std::fs::write(&candidate, b"").unwrap();
    assert_eq!(resolve_library(resolve_root.path()).unwrap(), candidate);
    let overriding = resolve_root.path().join("custom_library");
    std::fs::write(&overriding, b"").unwrap();
    set(LAYER_LIBRARY_ENV, overriding.to_str().unwrap());
    assert_eq!(resolve_library(resolve_root.path()).unwrap(), overriding);
    let missing = resolve_root.path().join("absent_library");
    set(LAYER_LIBRARY_ENV, missing.to_str().unwrap());
    let result = resolve_library(resolve_root.path());
    assert!(matches!(result, Err(Error::MissingLibrary(path)) if path == missing));
    remove(LAYER_LIBRARY_ENV);
    let empty = TempDirectory::new("resolve-empty");
    let result = resolve_library(empty.path());
    assert!(matches!(
        result,
        Err(Error::NoLibrary(name, key))
            if name == library_file_name() && key == LAYER_LIBRARY_ENV
    ));
    clear_environment();
}
