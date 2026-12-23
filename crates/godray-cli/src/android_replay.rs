use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use godray_core::{CaptureEnvironment, DeviceIdentity};

use crate::Error;
use crate::adb::{AdbTransport, checked, shell_quote, text};
use crate::replay_forward::{DirectoryPull, Plan, RemoteLayout, Upload};

const ANDROID_REPLAY_ENV: &str = "GODRAY_ANDROID_REPLAY_APK";
const HELPER_PACKAGE: &str = "dev.godray.replay";
const HELPER_COMPONENT: &str = "dev.godray.replay/android.app.NativeActivity";
pub(crate) const HELPER_FILES: &str = "/storage/emulated/0/Android/data/dev.godray.replay/files";
const REMOTE_PROPERTY_SEPARATOR: &str = "@@godray-property@@";
const ERROR_MARKER: &str = ".godray-error";
const INIT_WAIT_TENTHS: u32 = 300;
const JOB_WAIT_TENTHS: u32 = 36000;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn remote_path(token: &str, suffix: &str) -> String {
    format!("{HELPER_FILES}/{token}{suffix}")
}

pub(crate) fn execute_with_transport<T: AdbTransport + ?Sized>(
    transport: &mut T,
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    requested: Option<&str>,
) -> Result<String, Error> {
    execute_inner(transport, recorded, command, frame, requested, None)
}

fn execute_inner<T: AdbTransport + ?Sized>(
    transport: &mut T,
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    requested: Option<&str>,
    apk: Option<&Path>,
) -> Result<String, Error> {
    let serial = resolve_device(transport, requested, recorded)?;
    let abi = device_abi(transport, &serial)?;
    let host_apk = match apk {
        Some(path) => path.to_path_buf(),
        None => resolve_apk(&abi)?,
    };
    ensure_helper(transport, &serial, &host_apk)?;
    let token = format!(
        "r{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let plan = Plan::of(command, frame, &token, RemoteLayout::Android)?;
    for pull in &plan.pulls {
        if !pull.force && pull.host.exists() {
            return Err(Error::DestinationExists {
                path: pull.host.clone(),
            });
        }
    }
    let args_remote = remote_path(&token, ".args");
    let temp_args = TempArgs::create(&token, &plan.arguments)?;
    let outcome = stage_and_run(
        transport,
        &serial,
        &token,
        &plan,
        &temp_args.path,
        &args_remote,
    )
    .and_then(|outcome| finish(transport, &serial, &outcome, &plan));
    drop(temp_args);
    let cleanup = cleanup_remote(transport, &serial, &token, &plan, &args_remote);
    match (outcome, cleanup) {
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(output), Ok(_)) => Ok(output),
    }
}

struct TempArgs {
    path: PathBuf,
}

impl TempArgs {
    fn create(token: &str, arguments: &[String]) -> Result<Self, Error> {
        let path = std::env::temp_dir().join(format!("godray-android-args-{token}.txt"));
        let mut text = String::new();
        for argument in arguments {
            text.push_str(argument);
            text.push('\n');
        }
        std::fs::write(&path, text)?;
        Ok(Self { path })
    }
}

impl Drop for TempArgs {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Outcome {
    status: i32,
    stdout: String,
    stderr: String,
}

fn launch_activity<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    arguments: &str,
) -> Result<(), Error> {
    let command = format!("am start -n {HELPER_COMPONENT} {arguments}");
    let started = shell_checked(transport, serial, &command, "launch Android replay helper")?;
    if started
        .lines()
        .any(|line| line.trim_start().starts_with("Error"))
    {
        return Err(Error::Android(format!(
            "launching Android replay helper failed: {}",
            started.trim()
        )));
    }
    Ok(())
}

fn wait_for_status<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    token: &str,
    timeout_tenths: u32,
) -> Result<i32, Error> {
    let status = remote_path(token, ".status");
    let started = remote_path(token, ".started");
    let error_marker = remote_path("", ERROR_MARKER);
    let script = format!(
        "i=0; while [ ! -f {status} ]; do if [ -f {error_marker} ]; then echo @@godray-error; exit 0; fi; if command -v pidof >/dev/null 2>&1 && ! pidof {HELPER_PACKAGE} >/dev/null 2>&1 && {{ [ -f {started} ] || [ $i -ge 100 ]; }}; then echo @@godray-crashed; exit 0; fi; i=$((i+1)); if [ $i -ge {timeout_tenths} ]; then echo @@godray-timeout; exit 0; fi; sleep 0.1; done; cat {status}",
        status = shell_quote(&status),
        started = shell_quote(&started),
        error_marker = shell_quote(&error_marker),
    );
    let output = transport.run(&shell_args(serial, &script))?;
    let stdout = text(&output.stdout);
    let trimmed = stdout.trim();
    match trimmed {
        "@@godray-error" => {
            let message = read_remote_text(transport, serial, &error_marker)?;
            let message = message.trim();
            return Err(Error::Android(if message.is_empty() {
                "Android replay helper reported an error".to_owned()
            } else {
                format!("Android replay helper failed: {message}")
            }));
        }
        "@@godray-crashed" => {
            let stderr = read_remote_text(transport, serial, &remote_path(token, ".stderr"))?;
            let detail = stderr.trim();
            return Err(Error::Android(if detail.is_empty() {
                "Android replay helper crashed".to_owned()
            } else {
                format!("Android replay helper crashed: {detail}")
            }));
        }
        "@@godray-timeout" => {
            return Err(Error::Android("Android replay helper timed out".to_owned()));
        }
        _ => {}
    }
    if trimmed.is_empty() || output.status != 0 {
        let stderr = text(&output.stderr);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_owned()
        } else if trimmed.is_empty() {
            format!("exit status {}", output.status)
        } else {
            trimmed.to_owned()
        };
        return Err(Error::Android(format!(
            "Android replay helper wait failed: {detail}"
        )));
    }
    trimmed.parse::<i32>().map_err(|_| {
        Error::Android(format!(
            "Android replay helper returned an invalid status {trimmed:?}"
        ))
    })
}

fn stage_and_run<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    token: &str,
    plan: &Plan,
    args_local: &Path,
    args_remote: &str,
) -> Result<Outcome, Error> {
    let mut uploads = Vec::with_capacity(plan.uploads.len() + 1);
    uploads.push(Upload {
        host: args_local.to_path_buf(),
        remote: args_remote.to_owned(),
    });
    uploads.extend(plan.uploads.iter().map(|upload| Upload {
        host: upload.host.clone(),
        remote: upload.remote.clone(),
    }));
    for upload in &uploads {
        let args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("push"),
            upload.host.as_os_str().to_owned(),
            OsString::from(&upload.remote),
        ];
        checked(transport.run(&args)?, "push Android replay input")?;
    }
    let paths = uploads
        .iter()
        .map(|upload| shell_quote(&upload.remote))
        .collect::<Vec<_>>()
        .join(" ");
    shell_checked(
        transport,
        serial,
        &format!("chmod 644 {paths}"),
        "make Android replay inputs readable by the helper",
    )?;
    launch_activity(
        transport,
        serial,
        &format!("--es token {}", shell_quote(token)),
    )?;
    let status = wait_for_status(transport, serial, token, JOB_WAIT_TENTHS)?;
    let job_stdout = read_remote_text(transport, serial, &remote_path(token, ".stdout"))?;
    let job_stderr = read_remote_text(transport, serial, &remote_path(token, ".stderr"))?;
    Ok(Outcome {
        status,
        stdout: job_stdout,
        stderr: job_stderr,
    })
}

fn read_remote_text<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    remote: &str,
) -> Result<String, Error> {
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("exec-out"),
        OsString::from("cat"),
        OsString::from(remote),
    ];
    let output = transport.run(&args)?;
    Ok(if output.status == 0 {
        text(&output.stdout)
    } else {
        String::new()
    })
}

fn remove_remote_paths<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    paths: &[String],
    context: &str,
) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    let quoted = paths
        .iter()
        .map(|path| shell_quote(path))
        .collect::<Vec<_>>()
        .join(" ");
    shell_checked(transport, serial, &format!("rm -f {quoted}"), context)?;
    Ok(())
}

fn remove_remote_directories<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    paths: &[String],
    context: &str,
) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    let quoted = paths
        .iter()
        .map(|path| shell_quote(path))
        .collect::<Vec<_>>()
        .join(" ");
    shell_checked(transport, serial, &format!("rm -rf {quoted}"), context)?;
    Ok(())
}

fn token_files(token: &str) -> Vec<String> {
    vec![
        remote_path(token, ".started"),
        remote_path(token, ".status"),
        remote_path(token, ".status.tmp"),
        remote_path(token, ".stdout"),
        remote_path(token, ".stderr"),
        remote_path("", ERROR_MARKER),
    ]
}

fn cleanup_remote<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    token: &str,
    plan: &Plan,
    args_remote: &str,
) -> Result<(), Error> {
    let mut paths = token_files(token);
    paths.push(args_remote.to_owned());
    for upload in &plan.uploads {
        paths.push(upload.remote.clone());
    }
    for pull in &plan.pulls {
        paths.push(pull.remote.clone());
    }
    let mut directories = Vec::with_capacity(plan.directories.len());
    for directory in &plan.directories {
        directories.push(directory.remote.clone());
    }
    let files = remove_remote_paths(
        transport,
        serial,
        &paths,
        "remove Android replay staging files",
    );
    let directories = remove_remote_directories(
        transport,
        serial,
        &directories,
        "remove Android replay output directories",
    );
    match (files, directories) {
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn finish<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    outcome: &Outcome,
    plan: &Plan,
) -> Result<String, Error> {
    for pull in &plan.pulls {
        if !remote_exists(transport, serial, &pull.remote)? {
            continue;
        }
        let mut temporary = pull.host.as_os_str().to_owned();
        temporary.push(format!(".{}.part", std::process::id()));
        let temporary = PathBuf::from(temporary);
        let _ = std::fs::remove_file(&temporary);
        let args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("exec-out"),
            OsString::from("cat"),
            OsString::from(&pull.remote),
        ];
        if let Err(error) = transport.copy_out(&args, &temporary) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        if pull.force {
            let _ = std::fs::remove_file(&pull.host);
        } else if pull.host.exists() {
            let _ = std::fs::remove_file(&temporary);
            return Err(Error::DestinationExists {
                path: pull.host.clone(),
            });
        }
        if let Err(error) = std::fs::rename(&temporary, &pull.host) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.into());
        }
    }
    for pull in &plan.directories {
        pull_directory(transport, serial, pull)?;
    }
    let stdout = substitute(&outcome.stdout, &plan.replacements);
    let stderr = substitute(&outcome.stderr, &plan.replacements);
    if outcome.status == 0 {
        if !stderr.is_empty() {
            crate::note(stderr.trim_end_matches('\n'));
        }
        return Ok(stdout);
    }
    let mut message = stderr.trim().to_owned();
    if let Some(rest) = message.strip_prefix("error ") {
        message = rest.to_owned();
    }
    if message.is_empty() {
        message = format!(
            "Android replay helper exited with status {}",
            outcome.status
        );
    }
    let error = Error::Remote {
        message,
        code: outcome.status,
    };
    Err(error.with_output(stdout))
}

fn pull_directory<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    pull: &DirectoryPull,
) -> Result<(), Error> {
    let output = transport.run(&shell_args(
        serial,
        &format!("ls -1 {}", shell_quote(&pull.remote)),
    ))?;
    if output.status != 0 {
        return Ok(());
    }
    let listing = text(&output.stdout);
    let names = listing
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if names.is_empty() {
        return Ok(());
    }
    for name in &names {
        if name.contains('/')
            || name.contains('\\')
            || *name == "."
            || *name == ".."
            || name.contains('\0')
        {
            return Err(Error::Android(format!(
                "Android replay output directory returned an invalid file name {name:?}"
            )));
        }
    }
    std::fs::create_dir_all(&pull.host)?;
    for name in names {
        let remote = format!("{}/{name}", pull.remote);
        let destination = pull.host.join(name);
        let mut temporary_path = destination.as_os_str().to_owned();
        temporary_path.push(format!(".{}.part", std::process::id()));
        let temporary = PathBuf::from(temporary_path);
        let _ = std::fs::remove_file(&temporary);
        let args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("exec-out"),
            OsString::from("cat"),
            OsString::from(&remote),
        ];
        if let Err(error) = transport.copy_out(&args, &temporary) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        if pull.force {
            let _ = std::fs::remove_file(&destination);
        } else if destination.exists() {
            let _ = std::fs::remove_file(&temporary);
            return Err(Error::DestinationExists { path: destination });
        }
        if let Err(error) = std::fs::rename(&temporary, &destination) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.into());
        }
    }
    Ok(())
}

fn substitute(input: &str, replacements: &[(String, String)]) -> String {
    let mut output = input.to_owned();
    for (from, to) in replacements {
        output = output.replace(from, to);
    }
    output
}

fn shell_args(serial: &str, command: &str) -> Vec<OsString> {
    vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("shell"),
        OsString::from(command),
    ]
}

fn shell_checked<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    command: &str,
    context: &str,
) -> Result<String, Error> {
    checked(transport.run(&shell_args(serial, command))?, context)
}

fn remote_exists<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    remote: &str,
) -> Result<bool, Error> {
    let output = transport.run(&shell_args(
        serial,
        &format!("test -f {}", shell_quote(remote)),
    ))?;
    Ok(output.status == 0)
}

fn resolve_device<T: AdbTransport + ?Sized>(
    transport: &mut T,
    requested: Option<&str>,
    recorded: &CaptureEnvironment,
) -> Result<String, Error> {
    let output = checked(
        transport.run(&[OsString::from("devices")])?,
        "list Android devices",
    )?;
    let mut ready = Vec::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let (Some(serial), Some(state)) = (parts.next(), parts.next()) else {
            continue;
        };
        if state == "device" {
            ready.push(serial.to_owned());
        }
    }
    if let Some(serial) = requested {
        if serial.trim().is_empty() {
            return Err(Error::Android(
                "Android device serial must not be empty".to_owned(),
            ));
        }
        if !ready.iter().any(|candidate| candidate == serial) {
            return Err(Error::Android(format!(
                "Android device {serial} is not connected"
            )));
        }
        return Ok(serial.to_owned());
    }
    if ready.is_empty() {
        return Err(Error::Android(
            "no ready Android device is connected".to_owned(),
        ));
    }
    let Some(captured) = &recorded.device else {
        if ready.len() == 1 {
            return Ok(ready.remove(0));
        }
        return Err(Error::Android(format!(
            "multiple Android devices are connected ({}); pass --device",
            ready.join(", ")
        )));
    };
    let mut matching = Vec::new();
    for serial in &ready {
        let candidate = device_identity(transport, serial)?;
        if device_matches(captured, &candidate) {
            matching.push(serial.clone());
        }
    }
    match matching.len() {
        1 => Ok(matching.remove(0)),
        0 => Err(Error::Android(format!(
            "no connected Android device matches the captured device {}; connected: {}",
            recorded.describe(),
            ready.join(", ")
        ))),
        _ => Err(Error::Android(format!(
            "multiple Android devices match the captured device ({}); pass --device",
            matching.join(", ")
        ))),
    }
}

fn device_identity<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
) -> Result<DeviceIdentity, Error> {
    let command = format!(
        "getprop ro.product.model; echo '{REMOTE_PROPERTY_SEPARATOR}'; getprop ro.build.fingerprint; echo '{REMOTE_PROPERTY_SEPARATOR}'; getprop ro.soc.model; echo '{REMOTE_PROPERTY_SEPARATOR}'; getprop ro.serialno"
    );
    let output = shell_checked(
        transport,
        serial,
        &command,
        "read Android device properties",
    )?;
    let mut parts = output.split(REMOTE_PROPERTY_SEPARATOR);
    let model = parts.next().unwrap_or("").trim().to_owned();
    let build = parts.next().unwrap_or("").trim().to_owned();
    let soc = parts.next().unwrap_or("").trim().to_owned();
    let serial = parts
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok(DeviceIdentity {
        serial,
        model,
        build,
        soc,
    })
}

fn device_matches(recorded: &DeviceIdentity, candidate: &DeviceIdentity) -> bool {
    if let (Some(left), Some(right)) = (&recorded.serial, &candidate.serial)
        && left != right
    {
        return false;
    }
    if !recorded.model.is_empty() && recorded.model != candidate.model {
        return false;
    }
    if !recorded.build.is_empty()
        && candidate.build != recorded.build
        && !candidate.build.starts_with(&recorded.build)
    {
        return false;
    }
    if !recorded.soc.is_empty() && !candidate.soc.is_empty() && recorded.soc != candidate.soc {
        return false;
    }
    true
}

fn device_abi<T: AdbTransport + ?Sized>(transport: &mut T, serial: &str) -> Result<String, Error> {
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
    if !abi
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(Error::Android(format!(
            "invalid Android device ABI {abi:?}"
        )));
    }
    match abi {
        "arm64-v8a" | "x86_64" => Ok(abi.to_owned()),
        other => Err(Error::Android(format!(
            "Android ABI {other} has no godray replay helper; supported ABIs are arm64-v8a and x86_64"
        ))),
    }
}

fn resolve_apk(abi: &str) -> Result<PathBuf, Error> {
    if let Some(configured) = std::env::var_os(ANDROID_REPLAY_ENV) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Ok(path);
        }
        return Err(Error::Android(format!(
            "Android replay helper override {ANDROID_REPLAY_ENV} points at {} which does not exist",
            path.display()
        )));
    }
    let directory = crate::launcher::executable_directory()?;
    let path = directory
        .join("android")
        .join(abi)
        .join("godray-replay.apk");
    if path.is_file() {
        Ok(path)
    } else {
        Err(Error::Android(format!(
            "packaged Android replay helper {} does not exist; build android/{abi}/godray-replay.apk or set {ANDROID_REPLAY_ENV}",
            path.display()
        )))
    }
}

fn install_apk<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    apk: &Path,
) -> Result<(), Error> {
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("install"),
        OsString::from("-r"),
        apk.as_os_str().to_owned(),
    ];
    let output = transport.run(&args)?;
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    if output.status == 0 && stdout.contains("Success") && !combined.contains("Failure") {
        return Ok(());
    }
    if combined.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE")
        || combined.contains("INSTALL_PARSE_FAILED_INCONSISTENT_CERTIFICATES")
    {
        let uninstall_args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("uninstall"),
            OsString::from(HELPER_PACKAGE),
        ];
        transport.run(&uninstall_args)?;
        let retry = transport.run(&args)?;
        let retry_stdout = text(&retry.stdout);
        let retry_stderr = text(&retry.stderr);
        let retry_combined = format!("{retry_stdout}\n{retry_stderr}");
        if retry.status == 0
            && retry_stdout.contains("Success")
            && !retry_combined.contains("Failure")
        {
            return Ok(());
        }
        return Err(Error::Android(format!(
            "cannot install Android replay helper {}: {}",
            apk.display(),
            retry_combined.trim()
        )));
    }
    Err(Error::Android(format!(
        "cannot install Android replay helper {}: {}",
        apk.display(),
        combined.trim()
    )))
}

fn ensure_helper<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    apk: &Path,
) -> Result<(), Error> {
    let bytes = std::fs::read(apk)?;
    let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
    let marker = remote_path("", &format!(".godray-replay-{hash:016x}"));
    if remote_exists(transport, serial, &marker)? {
        return Ok(());
    }
    install_apk(transport, serial, apk)?;
    let token = format!(
        "init-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let error_marker = remote_path("", ERROR_MARKER);
    shell_checked(
        transport,
        serial,
        &format!("rm -f {}", shell_quote(&error_marker)),
        "clear previous Android replay helper error",
    )?;
    launch_activity(
        transport,
        serial,
        &format!("--es action init --es token {}", shell_quote(&token)),
    )?;
    let status = wait_for_status(transport, serial, &token, INIT_WAIT_TENTHS);
    let cleanup = remove_remote_paths(
        transport,
        serial,
        &token_files(&token),
        "remove Android replay helper initialization files",
    );
    let status = status?;
    cleanup?;
    if status != 0 {
        return Err(Error::Android(format!(
            "Android replay helper initialization failed with status {status}"
        )));
    }
    shell_checked(
        transport,
        serial,
        &format!("touch {}", shell_quote(&marker)),
        "record the installed Android replay helper",
    )?;
    Ok(())
}
