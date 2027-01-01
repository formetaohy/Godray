use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use godray_vulkan::layer::{
    ANDROID_ACTIVE_PROPERTY, ANDROID_APP_PROPERTY, ANDROID_CAPTURE_RELATIVE_PATH,
    ANDROID_FRAME_PROPERTY, ANDROID_LAYER_FILE_NAME, ANDROID_MAX_BYTES_PROPERTY,
    ANDROID_PATH_PROPERTY, ANDROID_PROCESS_PROPERTY, LAYER_NAME,
};

use crate::Error;
use crate::adb::{AdbTransport, ProcessTransport, checked, shell_quote};

pub struct AndroidCaptureOutcome {
    pub path: PathBuf,
    pub exit_code: Option<i32>,
}

const ANDROID_LAYER_ENV: &str = "GODRAY_ANDROID_LAYER_LIBRARY";
const DEFAULT_TIMEOUT_SECONDS: u64 = 60;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const DEVICE_SETTINGS: [&str; 4] = [
    "enable_gpu_debug_layers",
    "gpu_debug_app",
    "gpu_debug_layers",
    "gpu_debug_layer_app",
];
const CAPTURE_PROPERTIES: [&str; 6] = [
    ANDROID_ACTIVE_PROPERTY,
    ANDROID_PATH_PROPERTY,
    ANDROID_FRAME_PROPERTY,
    ANDROID_MAX_BYTES_PROPERTY,
    ANDROID_APP_PROPERTY,
    ANDROID_PROCESS_PROPERTY,
];

pub struct AndroidCaptureArgs {
    pub device: Option<String>,
    pub package: Option<String>,
    pub process: Option<String>,
    pub activity: Option<String>,
    pub out: Option<PathBuf>,
    pub frames: String,
    pub timeout: Option<u64>,
    pub exit_after_capture: bool,
    pub max_output_bytes: Option<u64>,
    pub layer: Option<PathBuf>,
    pub adb: Option<PathBuf>,
    pub validate: bool,
}

pub fn run(args: AndroidCaptureArgs) -> Result<AndroidCaptureOutcome, Error> {
    let executable = crate::adb::resolve_executable(args.adb.as_deref())?;
    let mut transport = ProcessTransport::new(executable);
    run_with_transport(&mut transport, args)
}

pub(crate) fn run_with_transport<T: AdbTransport + ?Sized>(
    transport: &mut T,
    args: AndroidCaptureArgs,
) -> Result<AndroidCaptureOutcome, Error> {
    let package = resolve_package(&args)?;
    if let Some(process) = &args.process {
        validate_identifier(process, "process", |byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':')
        })?;
    }
    let (first_frame, last_frame) = godray_vulkan::layer::host::parse_frame_range(&args.frames)
        .ok_or_else(|| Error::Android(format!("invalid capture frame range {:?}", args.frames)))?;
    let request = godray_vulkan::layer::CaptureRequest::new(
        PathBuf::from("android-capture.godray"),
        first_frame,
        last_frame,
        args.max_output_bytes,
    )
    .map_err(|error| Error::Android(format!("invalid capture configuration: {error}")))?;
    let frames = if first_frame == last_frame {
        first_frame.to_string()
    } else {
        format!("{first_frame}..{last_frame}")
    };
    let output = match &args.out {
        Some(path) => crate::launcher::absolute(path)?,
        None => crate::launcher::absolute(&PathBuf::from(format!(
            "capture-{}.godray",
            crate::launcher::unix_seconds()
        )))?,
    };
    if output.exists() {
        return Err(Error::DestinationExists { path: output });
    }
    let serial = resolve_device(transport, args.device.as_deref())?;
    let layer = resolve_layer(transport, &serial, args.layer.as_deref())?;
    let saved_settings = save_settings(transport, &serial)?;
    let saved_properties = save_properties(transport, &serial)?;
    let staging = format!("/data/local/tmp/godray-capture-{}", std::process::id());
    let outcome = capture_remote(
        transport,
        &serial,
        &package,
        &args,
        &layer,
        &staging,
        &frames,
        request.max_bytes,
        &output,
    );
    let cleanup = cleanup_remote(
        transport,
        &serial,
        &package,
        &args,
        &staging,
        &saved_settings,
        &saved_properties,
    );
    match (outcome, cleanup) {
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(AndroidCaptureOutcome {
            path: output,
            exit_code: None,
        }),
    }
}

fn capture_remote<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    package: &str,
    args: &AndroidCaptureArgs,
    layer: &Path,
    staging: &str,
    frames: &str,
    max_bytes: Option<u64>,
    output: &Path,
) -> Result<(), Error> {
    let remote_layer = format!("{staging}/{ANDROID_LAYER_FILE_NAME}");
    shell_checked(
        transport,
        serial,
        &format!("mkdir -p {}", shell_quote(staging)),
        "create Android layer staging directory",
    )?;
    let local_layer = layer.to_string_lossy().into_owned();
    let push = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("push"),
        OsString::from(local_layer),
        OsString::from(&remote_layer),
    ];
    let pushed = transport.run(&push)?;
    checked(pushed, "push Android capture layer")?;
    shell_checked(
        transport,
        serial,
        &format!(
            "run-as {} cp {} .",
            shell_quote(package),
            shell_quote(&remote_layer)
        ),
        "deploy Android capture layer into the application",
    )?;
    shell_checked(
        transport,
        serial,
        &format!("run-as {} mkdir -p cache", shell_quote(package)),
        "create the Android capture cache directory",
    )?;
    shell_checked(
        transport,
        serial,
        &run_as_shell(package, "rm -f cache/godray.godray cache/godray.godray.*"),
        "clear the previous Android capture",
    )?;
    let debug_layers = if args.validate {
        format!("VK_LAYER_KHRONOS_validation:{LAYER_NAME}")
    } else {
        LAYER_NAME.to_owned()
    };
    for (key, value) in [
        ("enable_gpu_debug_layers", "1"),
        ("gpu_debug_app", package),
        ("gpu_debug_layers", debug_layers.as_str()),
        ("gpu_debug_layer_app", package),
    ] {
        shell_checked(
            transport,
            serial,
            &format!("settings put global {key} {}", shell_quote(value)),
            "configure Android GPU debug layers",
        )?;
    }
    let max_bytes_text = max_bytes.map(|value| value.to_string()).unwrap_or_default();
    for (name, value) in [
        (ANDROID_ACTIVE_PROPERTY, "1"),
        (ANDROID_PATH_PROPERTY, ""),
        (ANDROID_FRAME_PROPERTY, frames),
        (ANDROID_MAX_BYTES_PROPERTY, max_bytes_text.as_str()),
        (ANDROID_APP_PROPERTY, package),
        (
            ANDROID_PROCESS_PROPERTY,
            args.process.as_deref().unwrap_or(""),
        ),
    ] {
        shell_checked(
            transport,
            serial,
            &format!("setprop {name} {}", shell_quote(value)),
            "configure Android capture properties",
        )?;
    }
    shell_checked(
        transport,
        serial,
        &format!("am force-stop {}", shell_quote(package)),
        "stop the Android application",
    )?;
    let activity = match &args.activity {
        Some(activity) => normalize_component(package, activity),
        None => resolve_activity(transport, serial, package)?,
    };
    let started = shell_checked(
        transport,
        serial,
        &format!("am start -n {}", shell_quote(&activity)),
        "launch the Android application",
    )?;
    if started
        .lines()
        .any(|line| line.trim_start().starts_with("Error"))
    {
        return Err(Error::Android(format!(
            "launching {activity} failed: {}",
            started.trim()
        )));
    }
    let deadline =
        Instant::now() + Duration::from_secs(args.timeout.unwrap_or(DEFAULT_TIMEOUT_SECONDS));
    loop {
        if remote_exists(transport, serial, package, "cache/godray.godray.failure")? {
            let failure =
                read_remote_text(transport, serial, package, "cache/godray.godray.failure")?;
            return Err(Error::CaptureFailed {
                path: output.to_path_buf(),
                message: format!("Android capture failed: {}", failure.trim()),
            });
        }
        if remote_exists(transport, serial, package, ANDROID_CAPTURE_RELATIVE_PATH)? {
            pull_capture(transport, serial, package, output)?;
            return Ok(());
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(Error::NoCapture {
                path: output.to_path_buf(),
                exit_code: None,
                frames: frames.to_owned(),
            });
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(POLL_INTERVAL.min(remaining));
    }
}

fn pull_capture<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    package: &str,
    output: &Path,
) -> Result<(), Error> {
    let mut temporary = output.as_os_str().to_owned();
    temporary.push(format!(".{}.part", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let _ = std::fs::remove_file(&temporary);
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("exec-out"),
        OsString::from("run-as"),
        OsString::from(package),
        OsString::from("cat"),
        OsString::from(ANDROID_CAPTURE_RELATIVE_PATH),
    ];
    transport.copy_out(&args, &temporary)?;
    if let Err(error) = crate::launcher::verify_capture(&temporary) {
        let _ = std::fs::remove_file(&temporary);
        return Err(Error::Capture(error));
    }
    if output.exists() {
        let _ = std::fs::remove_file(&temporary);
        return Err(Error::DestinationExists {
            path: output.to_path_buf(),
        });
    }
    if let Err(error) = std::fs::rename(&temporary, output) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(())
}

fn cleanup_remote<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    package: &str,
    args: &AndroidCaptureArgs,
    staging: &str,
    saved_settings: &[(&'static str, Option<String>)],
    saved_properties: &[(&'static str, Option<String>)],
) -> Result<(), Error> {
    let mut first_error = None;
    for name in CAPTURE_PROPERTIES {
        let previous = saved_properties
            .iter()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value.as_deref())
            .unwrap_or("");
        let command = format!("setprop {name} {}", shell_quote(previous));
        if let Err(error) = shell_checked(
            transport,
            serial,
            &command,
            "restore Android capture properties",
        ) {
            first_error.get_or_insert(error);
        }
    }
    for (key, previous) in saved_settings {
        let command = match previous {
            Some(value) => format!("settings put global {key} {}", shell_quote(value)),
            None => format!("settings delete global {key}"),
        };
        if let Err(error) = shell_checked(
            transport,
            serial,
            &command,
            "restore Android GPU debug layer settings",
        ) {
            first_error.get_or_insert(error);
        }
    }
    if let Err(error) = shell_checked(
        transport,
        serial,
        &format!("rm -rf {}", shell_quote(staging)),
        "remove Android layer staging directory",
    ) {
        first_error.get_or_insert(error);
    }
    if let Err(error) = shell_checked(
        transport,
        serial,
        &run_as_shell(
            package,
            "rm -f libVkLayer_GODRAY_capture.so cache/godray.godray cache/godray.godray.*",
        ),
        "remove Android capture files",
    ) {
        first_error.get_or_insert(error);
    }
    if args.exit_after_capture
        && let Err(error) = shell_checked(
            transport,
            serial,
            &format!("am force-stop {}", shell_quote(package)),
            "stop the Android application",
        )
    {
        first_error.get_or_insert(error);
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn resolve_package(args: &AndroidCaptureArgs) -> Result<String, Error> {
    let package = match (&args.package, &args.process) {
        (Some(package), _) => package.clone(),
        (None, Some(process)) => process
            .split(':')
            .next()
            .filter(|package| !package.is_empty())
            .ok_or_else(|| Error::Android("process must name an Android package".to_owned()))?
            .to_owned(),
        (None, None) => {
            return Err(Error::Android(
                "an Android package or process name is required".to_owned(),
            ));
        }
    };
    validate_identifier(&package, "package", |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_')
    })?;
    if let Some(process) = &args.process
        && process != &package
        && !process.starts_with(&format!("{package}:"))
    {
        return Err(Error::Android(format!(
            "process {process} does not belong to package {package}"
        )));
    }
    Ok(package)
}

fn validate_identifier(value: &str, kind: &str, allowed: impl Fn(u8) -> bool) -> Result<(), Error> {
    if value.is_empty() || !value.bytes().all(allowed) {
        return Err(Error::Android(format!(
            "invalid Android {kind} name {value:?}"
        )));
    }
    Ok(())
}

fn resolve_device<T: AdbTransport + ?Sized>(
    transport: &mut T,
    requested: Option<&str>,
) -> Result<String, Error> {
    if let Some(serial) = requested {
        if serial.trim().is_empty() {
            return Err(Error::Android("device serial must not be empty".to_owned()));
        }
        return Ok(serial.to_owned());
    }
    let output = checked(
        transport.run(&[OsString::from("devices")])?,
        "list Android devices",
    )?;
    let mut ready = Vec::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        if state == "device" {
            ready.push(serial.to_owned());
        }
    }
    match ready.len() {
        1 => Ok(ready.remove(0)),
        0 => Err(Error::Android(
            "no ready Android device is connected".to_owned(),
        )),
        _ => Err(Error::Android(format!(
            "multiple Android devices are connected ({}); pass --device",
            ready.join(", ")
        ))),
    }
}

fn resolve_layer<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    explicit: Option<&Path>,
) -> Result<PathBuf, Error> {
    if let Some(path) = explicit {
        return require_layer(path, "--layer");
    }
    if let Some(configured) = std::env::var_os(ANDROID_LAYER_ENV) {
        return require_layer(&PathBuf::from(configured), ANDROID_LAYER_ENV);
    }
    let abi = shell_checked(
        transport,
        serial,
        "getprop ro.product.cpu.abi",
        "read the Android device ABI",
    )?;
    let abi = abi.trim();
    if abi.is_empty() {
        return Err(Error::Android(
            "the Android device did not report ro.product.cpu.abi".to_owned(),
        ));
    }
    validate_identifier(abi, "ABI", |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
    })?;
    let candidate = crate::launcher::executable_directory()?
        .join("android")
        .join(abi)
        .join(ANDROID_LAYER_FILE_NAME);
    require_layer(&candidate, "packaged Android layer")
}

fn require_layer(path: &Path, source: &str) -> Result<PathBuf, Error> {
    if !path.is_file() {
        return Err(Error::Android(format!(
            "{source} Android capture layer {} does not exist",
            path.display()
        )));
    }
    Ok(path.to_path_buf())
}

fn save_settings<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
) -> Result<Vec<(&'static str, Option<String>)>, Error> {
    let mut values = Vec::with_capacity(DEVICE_SETTINGS.len());
    for key in DEVICE_SETTINGS {
        let value = shell_checked(
            transport,
            serial,
            &format!("settings get global {key}"),
            "read Android GPU debug layer settings",
        )?;
        let value = value.trim();
        let value = if value.is_empty() || value == "null" {
            None
        } else {
            Some(value.to_owned())
        };
        values.push((key, value));
    }
    Ok(values)
}

fn save_properties<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
) -> Result<Vec<(&'static str, Option<String>)>, Error> {
    let mut values = Vec::with_capacity(CAPTURE_PROPERTIES.len());
    for name in CAPTURE_PROPERTIES {
        let value = shell_checked(
            transport,
            serial,
            &format!("getprop {name}"),
            "read Android capture properties",
        )?;
        let value = value.trim();
        let value = (!value.is_empty()).then(|| value.to_owned());
        values.push((name, value));
    }
    Ok(values)
}

fn resolve_activity<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    package: &str,
) -> Result<String, Error> {
    let output = shell_checked(
        transport,
        serial,
        &format!(
            "cmd package resolve-activity --brief {}",
            shell_quote(package)
        ),
        "resolve the Android launcher activity",
    )?;
    let component = output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.contains('/') && !line.starts_with('-'))
        .ok_or_else(|| {
            Error::Android(format!(
                "package {package} has no launchable activity; pass --activity"
            ))
        })?;
    Ok(component.to_owned())
}

fn normalize_component(package: &str, activity: &str) -> String {
    if activity.contains('/') || activity.starts_with(package) {
        activity.to_owned()
    } else {
        format!("{package}/{activity}")
    }
}

fn shell_checked<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    command: &str,
    context: &str,
) -> Result<String, Error> {
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("shell"),
        OsString::from(command),
    ];
    checked(transport.run(&args)?, context)
}

fn remote_exists<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    package: &str,
    relative: &str,
) -> Result<bool, Error> {
    let command = run_as_shell(package, &format!("test -f {relative}"));
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("shell"),
        OsString::from(command),
    ];
    Ok(transport.run(&args)?.status == 0)
}

fn read_remote_text<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    package: &str,
    relative: &str,
) -> Result<String, Error> {
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("exec-out"),
        OsString::from("run-as"),
        OsString::from(package),
        OsString::from("cat"),
        OsString::from(relative),
    ];
    let output = transport.run(&args)?;
    checked(output, "read Android capture failure")
}

fn run_as_shell(package: &str, command: &str) -> String {
    format!(
        "run-as {} sh -c {}",
        shell_quote(package),
        shell_quote(command)
    )
}
