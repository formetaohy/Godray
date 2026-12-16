use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lampas_capture::{
    ANDROID_ACTIVE_PROPERTY, ANDROID_APP_PROPERTY, ANDROID_CAPTURE_RELATIVE_PATH,
    ANDROID_FRAME_PROPERTY, ANDROID_LAYER_FILE_NAME, ANDROID_MAX_BYTES_PROPERTY,
    ANDROID_PATH_PROPERTY, ANDROID_PROCESS_PROPERTY, LAYER_NAME,
};

use crate::Error;

pub struct AndroidCaptureOutcome {
    pub path: PathBuf,
    pub exit_code: Option<i32>,
}

const ANDROID_LAYER_ENV: &str = "LAMPAS_ANDROID_LAYER_LIBRARY";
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
}

pub(crate) struct AdbOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub(crate) trait AdbTransport {
    fn run(&mut self, args: &[OsString]) -> Result<AdbOutput, Error>;
    fn copy_out(&mut self, args: &[OsString], destination: &Path) -> Result<(), Error>;
}

struct ProcessTransport {
    executable: PathBuf,
}

impl AdbTransport for ProcessTransport {
    fn run(&mut self, args: &[OsString]) -> Result<AdbOutput, Error> {
        let output = Command::new(&self.executable)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                Error::Android(format!("cannot run {}: {error}", self.executable.display()))
            })?;
        Ok(AdbOutput {
            status: output.status.code().unwrap_or(-1),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    fn copy_out(&mut self, args: &[OsString], destination: &Path) -> Result<(), Error> {
        let file = File::create(destination)?;
        let child = Command::new(&self.executable)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(file))
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                Error::Android(format!("cannot run {}: {error}", self.executable.display()))
            })?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            let detail = if output.stderr.is_empty() {
                format!("exit status {}", output.status)
            } else {
                text(&output.stderr).trim().to_owned()
            };
            return Err(Error::Android(format!(
                "{} failed: {detail}",
                self.executable.display()
            )));
        }
        Ok(())
    }
}

pub fn run(args: AndroidCaptureArgs) -> Result<AndroidCaptureOutcome, Error> {
    let mut transport = ProcessTransport {
        executable: args.adb.clone().unwrap_or_else(|| PathBuf::from("adb")),
    };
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
    let (first_frame, last_frame) = lampas_capture::host::parse_frame_range(&args.frames)
        .ok_or_else(|| Error::Android(format!("invalid capture frame range {:?}", args.frames)))?;
    let request = lampas_capture::CaptureRequest::new(
        PathBuf::from("android-capture.lcap"),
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
            "capture-{}.lcap",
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
    let staging = format!("/data/local/tmp/lampas-capture-{}", std::process::id());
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
        &run_as_shell(package, "rm -f cache/lampas.lcap cache/lampas.lcap.*"),
        "clear the previous Android capture",
    )?;
    for (key, value) in [
        ("enable_gpu_debug_layers", "1"),
        ("gpu_debug_app", package),
        ("gpu_debug_layers", LAYER_NAME),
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
        if remote_exists(transport, serial, package, "cache/lampas.lcap.failure")? {
            let failure =
                read_remote_text(transport, serial, package, "cache/lampas.lcap.failure")?;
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
    if let Err(error) = lampas_format::RawFile::open(&temporary) {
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
            "rm -f libVkLayer_LAMPAS_capture.so cache/lampas.lcap cache/lampas.lcap.*",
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

fn checked(output: AdbOutput, context: &str) -> Result<String, Error> {
    if output.status != 0 {
        let stderr = text(&output.stderr).trim().to_owned();
        let stdout = text(&output.stdout).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(Error::Android(format!("{context}: {detail}")));
    }
    Ok(text(&output.stdout))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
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

fn shell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    use lampas_core::GraphicsApi;
    use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
    use lampas_model::Record;

    use super::*;

    struct DeviceFile {
        relative: String,
        bytes: Vec<u8>,
    }

    struct FakeAdb {
        commands: Vec<String>,
        settings: BTreeMap<String, String>,
        properties: BTreeMap<String, String>,
        files: Vec<DeviceFile>,
        app_files: Vec<String>,
        activity: String,
        launch_error: Option<String>,
        capture_on_launch: Option<Vec<u8>>,
        abi: String,
        serials: Vec<(String, String)>,
    }

    impl FakeAdb {
        fn new() -> Self {
            Self {
                commands: Vec::new(),
                settings: BTreeMap::new(),
                properties: BTreeMap::new(),
                files: Vec::new(),
                app_files: Vec::new(),
                activity: "com.example.app/.MainActivity".to_owned(),
                launch_error: None,
                capture_on_launch: None,
                abi: "arm64-v8a".to_owned(),
                serials: vec![("emulator-5554".to_owned(), "device".to_owned())],
            }
        }

        fn command_text(args: &[OsString]) -> String {
            args.iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        }

        fn device_file(&self, relative: &str) -> Option<&DeviceFile> {
            self.files.iter().find(|file| file.relative == relative)
        }
    }

    impl AdbTransport for FakeAdb {
        fn run(&mut self, args: &[OsString]) -> Result<AdbOutput, Error> {
            let command = Self::command_text(args);
            self.commands.push(command.clone());
            let parts: Vec<&str> = command.split(' ').collect();
            if parts.first() == Some(&"devices") {
                let mut stdout = String::from("List of devices attached\n");
                for (serial, state) in &self.serials {
                    stdout.push_str(&format!("{serial}\t{state}\n"));
                }
                return Ok(AdbOutput {
                    status: 0,
                    stdout: stdout.into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if parts.contains(&"push") {
                return Ok(AdbOutput {
                    status: 0,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                });
            }
            if parts.contains(&"exec-out") {
                let target = parts.last().copied().unwrap_or("");
                if let Some(file) = self.device_file(target) {
                    return Ok(AdbOutput {
                        status: 0,
                        stdout: file.bytes.clone(),
                        stderr: Vec::new(),
                    });
                }
                if let Some(message) = self
                    .properties
                    .get("__failure")
                    .filter(|_| target.ends_with(".failure"))
                {
                    return Ok(AdbOutput {
                        status: 0,
                        stdout: message.as_bytes().to_vec(),
                        stderr: Vec::new(),
                    });
                }
                return Ok(AdbOutput {
                    status: 1,
                    stdout: Vec::new(),
                    stderr: b"not found".to_vec(),
                });
            }
            if !parts.contains(&"shell") {
                return Ok(AdbOutput {
                    status: 0,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                });
            }
            let command = command
                .split_once(" shell ")
                .map(|(_, rest)| rest)
                .unwrap_or("");
            if command == "getprop ro.product.cpu.abi" {
                return Ok(AdbOutput {
                    status: 0,
                    stdout: self.abi.as_bytes().to_vec(),
                    stderr: Vec::new(),
                });
            }
            if let Some(rest) = command.strip_prefix("settings get global ") {
                let value = self
                    .settings
                    .get(rest)
                    .cloned()
                    .unwrap_or_else(|| "null".to_owned());
                return Ok(AdbOutput {
                    status: 0,
                    stdout: format!("{value}\n").into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if let Some(rest) = command.strip_prefix("settings put global ") {
                let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
                self.settings
                    .insert(key.to_owned(), unquote(value).to_owned());
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("settings delete global ") {
                self.settings.remove(rest.trim());
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("setprop ") {
                let (name, value) = rest.split_once(' ').unwrap_or((rest, ""));
                let value = unquote(value);
                if value.is_empty() {
                    self.properties.remove(name);
                } else {
                    self.properties.insert(name.to_owned(), value.to_owned());
                }
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("getprop ") {
                let value = self
                    .properties
                    .get(rest.trim())
                    .cloned()
                    .unwrap_or_default();
                return Ok(AdbOutput {
                    status: 0,
                    stdout: value.into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if command.starts_with("am force-stop ") {
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("cmd package resolve-activity --brief ") {
                let package = unquote(rest);
                if self.activity.starts_with(package) {
                    return Ok(AdbOutput {
                        status: 0,
                        stdout: format!("priority=0\n{}\n", self.activity).into_bytes(),
                        stderr: Vec::new(),
                    });
                }
                return Ok(AdbOutput {
                    status: 1,
                    stdout: Vec::new(),
                    stderr: b"no activity".to_vec(),
                });
            }
            if command.starts_with("am start -n ") {
                if let Some(message) = self.launch_error.clone() {
                    return Ok(AdbOutput {
                        status: 1,
                        stdout: Vec::new(),
                        stderr: message.into_bytes(),
                    });
                }
                if let Some(bytes) = self.capture_on_launch.take() {
                    self.files
                        .retain(|file| file.relative != "cache/lampas.lcap");
                    self.files.push(DeviceFile {
                        relative: "cache/lampas.lcap".to_owned(),
                        bytes,
                    });
                }
                return Ok(AdbOutput {
                    status: 0,
                    stdout: b"Starting: Intent { cmp=com.example.app/.MainActivity }\n".to_vec(),
                    stderr: Vec::new(),
                });
            }
            if command.contains(" sh -c ") {
                let quoted = command
                    .split_once(" sh -c ")
                    .map(|(_, rest)| rest)
                    .unwrap_or("");
                let inner = unquote(quoted);
                if let Some(relative) = inner.strip_prefix("test -f ") {
                    return Ok(AdbOutput {
                        status: if self.files.iter().any(|f| f.relative == relative) {
                            0
                        } else {
                            1
                        },
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    });
                }
                if inner.starts_with("rm -f ") || inner.starts_with("mkdir ") {
                    if inner.starts_with("rm -f ") && inner.contains("libVkLayer") {
                        self.app_files.clear();
                    }
                    return Ok(AdbOutput::ok());
                }
            }
            if command.contains("cp ") || command.starts_with("run-as ") {
                return Ok(AdbOutput::ok());
            }
            Ok(AdbOutput::ok())
        }

        fn copy_out(&mut self, args: &[OsString], destination: &Path) -> Result<(), Error> {
            let command = Self::command_text(args);
            self.commands.push(command);
            let target = args.last().unwrap().to_string_lossy().into_owned();
            if let Some(file) = self.device_file(&target) {
                std::fs::write(destination, &file.bytes)?;
                return Ok(());
            }
            Err(Error::Android("remote capture file missing".to_owned()))
        }
    }

    impl AdbOutput {
        fn ok() -> Self {
            Self {
                status: 0,
                stdout: Vec::new(),
                stderr: Vec::new(),
            }
        }
    }

    fn unquote(value: &str) -> &str {
        let value = value.trim();
        value
            .strip_prefix('\'')
            .and_then(|value| value.strip_suffix('\''))
            .unwrap_or(value)
    }

    fn capture_fixture() -> Vec<u8> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lampas-android-fixture-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fixture.lcap");
        let target = SpoolTarget::beside(&path);
        let mut frames = ChunkSpool::new(&target);
        frames
            .push(
                ids::FRAME_BEGIN,
                Category::Metadata,
                &Record::FrameBegin(1).encode().unwrap(),
            )
            .unwrap();
        frames
            .push(
                ids::FRAME_END,
                Category::Metadata,
                &Record::FrameEnd(1).encode().unwrap(),
            )
            .unwrap();
        let objects = ChunkSpool::new(&target);
        let contents = ChunkSpool::new(&target);
        let recordings = ChunkSpool::new(&target);
        lampas_format::write(
            &path,
            GraphicsApi::Vulkan,
            &[
                Section {
                    kind: SectionKind::Objects,
                    spool: &objects,
                },
                Section {
                    kind: SectionKind::Contents,
                    spool: &contents,
                },
                Section {
                    kind: SectionKind::Recordings,
                    spool: &recordings,
                },
                Section {
                    kind: SectionKind::Frames,
                    spool: &frames,
                },
            ],
        )
        .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(dir);
        bytes
    }

    fn scratch(name: &str) -> PathBuf {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-android-test-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn layer_file(dir: &Path) -> PathBuf {
        let path = dir.join("libVkLayer_LAMPAS_capture.so");
        std::fs::write(&path, b"layer").unwrap();
        path
    }

    fn args(dir: &Path, out: &Path) -> AndroidCaptureArgs {
        AndroidCaptureArgs {
            device: None,
            package: Some("com.example.app".to_owned()),
            process: None,
            activity: None,
            out: Some(out.to_path_buf()),
            frames: "2..4".to_owned(),
            timeout: Some(1),
            exit_after_capture: true,
            max_output_bytes: Some(4096),
            layer: Some(layer_file(dir)),
            adb: None,
        }
    }

    #[test]
    fn android_capture_deploys_launches_pulls_and_restores_settings() {
        let dir = scratch("success");
        let output = dir.join("capture.lcap");
        let mut fake = FakeAdb::new();
        fake.settings.insert(
            "gpu_debug_layers".to_owned(),
            "VK_LAYER_KHRONOS_validation".to_owned(),
        );
        fake.properties
            .insert("debug.lampas.capture".to_owned(), "old".to_owned());
        fake.capture_on_launch = Some(capture_fixture());
        let outcome =
            run_with_transport(&mut fake, args(&dir, &output)).expect("android capture succeeds");
        assert_eq!(outcome.path, output);
        assert!(output.is_file());
        assert!(lampas_format::RawFile::open(&output).is_ok());
        assert_eq!(
            fake.settings.get("gpu_debug_layers").map(String::as_str),
            Some("VK_LAYER_KHRONOS_validation")
        );
        assert_eq!(
            fake.properties
                .get("debug.lampas.capture")
                .map(String::as_str),
            Some("old")
        );
        assert!(!fake.properties.contains_key("debug.lampas.capture_app"));
        assert!(
            fake.commands.iter().any(|command| command.contains("push")
                && command.contains("libVkLayer_LAMPAS_capture.so"))
        );
        assert!(fake.commands.iter().any(|command| {
            command.contains("settings put global gpu_debug_layers 'VK_LAYER_LAMPAS_capture'")
        }));
        assert!(
            fake.commands
                .iter()
                .any(|command| { command.contains("setprop debug.lampas.capture_frames '2..4'") })
        );
        assert!(
            fake.commands.iter().any(|command| {
                command.contains("setprop debug.lampas.capture_max_bytes '4096'")
            })
        );
        assert!(
            fake.commands
                .iter()
                .any(|command| command.contains("am force-stop 'com.example.app'"))
        );
        assert!(
            fake.commands
                .iter()
                .any(|command| { command.contains("settings delete global gpu_debug_layer_app") })
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn android_capture_reports_remote_failure_and_restores_device_state() {
        let dir = scratch("failure");
        let output = dir.join("capture.lcap");
        let mut fake = FakeAdb::new();
        fake.files.push(DeviceFile {
            relative: "cache/lampas.lcap.failure".to_owned(),
            bytes: b"adreno shader compiler failed\n".to_vec(),
        });
        let error = match run_with_transport(&mut fake, args(&dir, &output)) {
            Err(error) => error,
            Ok(_) => panic!("remote failure must fail the capture"),
        };
        assert!(matches!(error, Error::CaptureFailed { .. }));
        assert!(error.to_string().contains("adreno shader compiler failed"));
        assert!(!output.exists());
        assert!(!fake.properties.contains_key("debug.lampas.capture"));
        assert!(
            fake.commands.iter().any(|command| {
                command.contains("settings delete global enable_gpu_debug_layers")
            })
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn android_capture_times_out_when_no_frame_is_written() {
        let dir = scratch("timeout");
        let output = dir.join("capture.lcap");
        let mut fake = FakeAdb::new();
        let mut capture = args(&dir, &output);
        capture.timeout = Some(0);
        let error = match run_with_transport(&mut fake, capture) {
            Err(error) => error,
            Ok(_) => panic!("missing capture must time out"),
        };
        assert!(matches!(error, Error::NoCapture { .. }));
        assert!(!output.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn android_capture_validates_targets_and_resolves_process_packages() {
        let dir = scratch("validation");
        let output = dir.join("capture.lcap");
        let mut invalid = args(&dir, &output);
        invalid.package = Some("com.example app".to_owned());
        let mut fake = FakeAdb::new();
        assert!(matches!(
            run_with_transport(&mut fake, invalid),
            Err(Error::Android(_))
        ));

        let mut missing = args(&dir, &output);
        missing.package = None;
        assert!(matches!(
            run_with_transport(&mut fake, missing),
            Err(Error::Android(_))
        ));

        let mut process = args(&dir, &output);
        process.package = None;
        process.process = Some("com.example.app:render".to_owned());
        fake.capture_on_launch = Some(capture_fixture());
        assert!(run_with_transport(&mut fake, process).is_ok());
        assert!(
            fake.commands
                .iter()
                .any(|command| command
                    .contains("setprop debug.lampas.capture_app 'com.example.app'"))
        );
        assert!(fake.commands.iter().any(|command| {
            command.contains("setprop debug.lampas.capture_process 'com.example.app:render'")
        }));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn android_capture_rejects_missing_layer_and_ambiguous_devices() {
        let dir = scratch("devices");
        let output = dir.join("capture.lcap");
        let mut fake = FakeAdb::new();
        fake.serials = vec![
            ("first".to_owned(), "device".to_owned()),
            ("second".to_owned(), "device".to_owned()),
        ];
        let error = match run_with_transport(&mut fake, args(&dir, &output)) {
            Err(error) => error,
            Ok(_) => panic!("multiple devices must be rejected"),
        };
        assert!(error.to_string().contains("multiple Android devices"));

        fake.serials = vec![("only".to_owned(), "device".to_owned())];
        let mut missing_layer = args(&dir, &output);
        missing_layer.layer = Some(dir.join("missing.so"));
        let error = match run_with_transport(&mut fake, missing_layer) {
            Err(error) => error,
            Ok(_) => panic!("missing layer must be rejected"),
        };
        assert!(error.to_string().contains("does not exist"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
