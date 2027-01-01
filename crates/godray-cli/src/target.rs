use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::time::{Duration, Instant};

use godray_control::{TargetRecord, TargetState, Trigger};

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    Vulkan,
    Direct3d,
    Opengl,
}

pub struct LaunchArgs {
    pub name: Option<String>,
    pub apis: Vec<Api>,
    pub log: Option<PathBuf>,
    pub program: Vec<OsString>,
    pub validation: bool,
}

pub struct CaptureArgs {
    pub target: Option<String>,
    pub out: Option<PathBuf>,
    pub api: Option<Api>,
    pub skip: u32,
    pub frames: u32,
    pub timeout: u64,
    pub max_bytes: Option<u64>,
    pub pdb_dir: Vec<PathBuf>,
}

pub struct StopArgs {
    pub target: Option<String>,
    pub timeout: u64,
}

pub struct ArmArgs {
    pub target: Option<String>,
}

fn control_error(error: godray_control::Error) -> Error {
    Error::Target(error.to_string())
}

fn target_alive(record: &TargetRecord) -> bool {
    godray_control::process_alive(record.pid)
        && (record.started == 0
            || godray_control::process_start_time(record.pid) == Some(record.started))
}

fn prune_dead(registry: &Path) -> Result<Vec<(TargetRecord, PathBuf)>, Error> {
    let mut live = Vec::new();
    for record in godray_control::list_targets(registry).map_err(control_error)? {
        let directory = godray_control::target_directory(registry, &record.name);
        if target_alive(&record) {
            live.push((record, directory));
        }
    }
    Ok(live)
}

fn find_record(registry: &Path, name: &str) -> Result<Option<(TargetRecord, PathBuf)>, Error> {
    for record in godray_control::list_targets(registry).map_err(control_error)? {
        if record.name == name {
            let directory = godray_control::target_directory(registry, &record.name);
            return Ok(Some((record, directory)));
        }
    }
    Ok(None)
}

fn resolve_target(
    registry: &Path,
    requested: Option<&str>,
) -> Result<(TargetRecord, PathBuf), Error> {
    match requested {
        Some(name) => {
            godray_control::validate_name(name).map_err(Error::Target)?;
            let Some((record, directory)) = find_record(registry, name)? else {
                return Err(Error::TargetUnknown {
                    name: name.to_owned(),
                });
            };
            if !target_alive(&record) {
                return Err(Error::TargetExited {
                    name: record.name,
                    pid: record.pid,
                });
            }
            Ok((record, directory))
        }
        None => {
            let mut live = prune_dead(registry)?;
            if live.is_empty() {
                return Err(Error::NoTargets);
            }
            let armed = live
                .iter()
                .filter(|(_, directory)| {
                    matches!(godray_control::read_status(directory), TargetState::Armed)
                })
                .map(|(record, _)| record.name.clone())
                .collect::<Vec<_>>();
            if armed.len() == 1 {
                let name = &armed[0];
                return Ok(live
                    .into_iter()
                    .find(|(record, _)| &record.name == name)
                    .expect("armed target exists"));
            }
            if live.len() == 1 {
                return Ok(live.remove(0));
            }
            let names = if armed.is_empty() {
                live.into_iter()
                    .map(|(record, _)| record.name)
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                armed.join(" ")
            };
            Err(Error::MultipleTargets { names })
        }
    }
}

#[cfg(windows)]
fn uninherit_standard_handles() {
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        let handle = unsafe { GetStdHandle(id) };
        if !handle.is_null() && handle as isize != -1 {
            let _ = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
        }
    }
}

#[cfg(not(windows))]
fn uninherit_standard_handles() {}

pub fn launch(args: LaunchArgs) -> Result<String, Error> {
    cleanup_stale_spools();
    let program = args.program.split_first().ok_or(Error::MissingProgram)?;
    let executable = PathBuf::from(program.0);
    let executable = if executable.is_relative() && executable.components().count() > 1 {
        crate::launcher::absolute(&executable)?
    } else {
        executable
    };
    let registry = godray_control::registry_directory();
    std::fs::create_dir_all(&registry)?;
    let name = match args.name {
        Some(name) => {
            godray_control::validate_name(&name).map_err(Error::Target)?;
            if let Some((record, _)) = find_record(&registry, &name)?
                && target_alive(&record)
            {
                return Err(Error::TargetRunning {
                    name,
                    pid: record.pid,
                });
            }
            let directory = godray_control::target_directory(&registry, &name);
            if directory.exists() {
                std::fs::remove_dir_all(&directory)?;
            }
            name
        }
        None => {
            let mut name = godray_control::generate_name();
            let mut suffix = 0u32;
            while godray_control::target_directory(&registry, &name).exists() {
                suffix = suffix.saturating_add(1);
                name = format!("{}-{suffix}", godray_control::generate_name());
            }
            name
        }
    };
    let directory = godray_control::target_directory(&registry, &name);
    std::fs::create_dir_all(&directory)?;
    let cleanup = |directory: &Path| {
        let _ = std::fs::remove_dir_all(directory);
    };
    let executable_dir = crate::launcher::executable_directory()?;
    let layer_library = match godray_vulkan::layer::resolve_library(&executable_dir) {
        Ok(library) => library,
        Err(error) => {
            cleanup(&directory);
            return Err(error.into());
        }
    };
    let layer_directory = directory.join("layer");
    if let Err(error) = godray_vulkan::layer::write_manifest(&layer_directory, &layer_library) {
        cleanup(&directory);
        return Err(error.into());
    }
    let log = match args.log {
        Some(path) => crate::launcher::absolute(&path)?,
        None => directory.join("output.log"),
    };
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let log_file = match File::create(&log) {
        Ok(file) => file,
        Err(error) => {
            cleanup(&directory);
            return Err(error.into());
        }
    };
    let stderr_file = match log_file.try_clone() {
        Ok(file) => file,
        Err(error) => {
            cleanup(&directory);
            return Err(error.into());
        }
    };
    let mut command = ProcessCommand::new(&executable);
    command.args(program.1);
    if let Some(directory) = executable
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty())
    {
        command.current_dir(directory);
    }
    command.stdin(Stdio::null());
    command.stdout(Stdio::from(log_file));
    command.stderr(Stdio::from(stderr_file));
    let vulkan = args.apis.contains(&Api::Vulkan);
    for (key, value) in godray_vulkan::layer::live_environment(
        &layer_directory,
        &directory,
        vulkan,
        args.validation,
    ) {
        command.env(key, value);
    }
    let apis = args
        .apis
        .iter()
        .map(|api| match api {
            Api::Vulkan => "vulkan",
            Api::Direct3d => "direct3d",
            Api::Opengl => "opengl",
        })
        .collect::<Vec<_>>()
        .join(",");
    command.env(godray_windows::APIS_ENV, apis);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let d3d_library = match crate::launcher::direct3d_library(&executable_dir) {
        Ok(library) if args.apis.contains(&Api::Direct3d) || args.apis.contains(&Api::Opengl) => {
            library
        }
        Ok(_) => None,
        Err(error) => {
            cleanup(&directory);
            return Err(error);
        }
    };
    if let Err(error) = godray_control::write_status(&directory, &TargetState::Armed) {
        cleanup(&directory);
        return Err(control_error(error));
    }
    uninherit_standard_handles();
    let mut child = match crate::launcher::spawn_captured(&mut command, d3d_library.as_deref()) {
        Ok(child) => child,
        Err((program, source)) => {
            cleanup(&directory);
            return Err(Error::Spawn { program, source });
        }
    };
    let pid = child.id();
    let started = godray_control::process_start_time(pid).unwrap_or(0);
    let record = TargetRecord {
        name: name.clone(),
        pid,
        started,
        log: log.clone(),
    };
    if let Err(error) = godray_control::write_target(&directory, &record) {
        let _ = child.kill();
        let _ = child.wait();
        cleanup(&directory);
        return Err(control_error(error));
    }
    drop(child);
    Ok(format!(
        "launch {} pid {} log {}\n",
        name,
        pid,
        log.display()
    ))
}

pub fn capture(args: CaptureArgs) -> Result<String, Error> {
    if args.frames == 0 {
        return Err(Error::Target(
            "capture frame count must be positive".to_owned(),
        ));
    }
    if args.skip.checked_add(args.frames).is_none() {
        return Err(Error::Target("capture frame range overflows".to_owned()));
    }
    if args.max_bytes == Some(0) {
        return Err(Error::Target(
            "capture size limit must be positive".to_owned(),
        ));
    }
    if args.timeout == 0 {
        return Err(Error::Target("capture timeout must be positive".to_owned()));
    }
    let registry = godray_control::registry_directory();
    let (record, directory) = resolve_target(&registry, args.target.as_deref())?;
    match godray_control::read_status(&directory) {
        TargetState::Armed => {}
        TargetState::Capturing => {
            return Err(Error::Target(format!(
                "target {} is already capturing",
                record.name
            )));
        }
        TargetState::Captured => {
            return Err(Error::Target(format!(
                "target {} already captured a frame; re-arm it with godray arm",
                record.name
            )));
        }
        TargetState::Failed(message) => return Err(Error::Target(message)),
    }
    let out = args.out.unwrap_or_else(|| {
        PathBuf::from(format!(
            "capture-{}.godray",
            crate::launcher::unix_seconds()
        ))
    });
    let out = crate::launcher::absolute(&out)?;
    if out.exists() {
        return Err(Error::DestinationExists { path: out });
    }
    godray_vulkan::layer::clear_failure(&out);
    let id = godray_control::fresh_id();
    let trigger = Trigger {
        id,
        path: out.clone(),
        api: args.api.map(|api| match api {
            Api::Vulkan => godray_control::TriggerApi::Vulkan,
            Api::Direct3d => godray_control::TriggerApi::Direct3d,
            Api::Opengl => godray_control::TriggerApi::OpenGL,
        }),
        skip: args.skip,
        frames: args.frames,
        max_bytes: args.max_bytes,
    };
    godray_control::write_trigger(&directory, &trigger).map_err(control_error)?;
    let finish_capture = |path: &Path| -> Result<String, Error> {
        godray_vulkan::layer::clear_failure(&out);
        crate::launcher::confirm_capture(path)?;
        if !args.pdb_dir.is_empty() {
            godray_direct3d::debug::embed_in_capture(path, &args.pdb_dir)?;
        }
        Ok(format!("capture {}\n", path.display()))
    };
    let deadline = Instant::now() + Duration::from_secs(args.timeout);
    loop {
        match godray_control::read_result(&directory, id) {
            Ok(Some(Ok(path))) => {
                godray_control::remove_result(&directory, id);
                return finish_capture(&path);
            }
            Ok(Some(Err(message))) => {
                godray_control::remove_result(&directory, id);
                godray_vulkan::layer::clear_failure(&out);
                return Err(Error::CaptureFailed { path: out, message });
            }
            Ok(None) => {}
            Err(error) => return Err(control_error(error)),
        }
        if let Some(message) = godray_vulkan::layer::read_failure(&out)? {
            godray_control::cancel_trigger(&directory, id);
            godray_vulkan::layer::clear_failure(&out);
            return Err(Error::CaptureFailed { path: out, message });
        }
        match godray_control::read_status(&directory) {
            TargetState::Failed(message) => {
                godray_control::cancel_trigger(&directory, id);
                godray_vulkan::layer::clear_failure(&out);
                return Err(Error::CaptureFailed { path: out, message });
            }
            TargetState::Captured => {
                if let Ok(Some(Ok(path))) = godray_control::read_result(&directory, id) {
                    godray_control::remove_result(&directory, id);
                    return finish_capture(&path);
                }
            }
            _ => {}
        }
        if !target_alive(&record) {
            if let Ok(Some(Ok(path))) = godray_control::read_result(&directory, id) {
                godray_control::remove_result(&directory, id);
                return finish_capture(&path);
            }
            godray_control::cancel_trigger(&directory, id);
            let message = godray_vulkan::layer::read_failure(&out)?;
            godray_vulkan::layer::clear_failure(&out);
            if let Some(message) = message {
                return Err(Error::CaptureFailed { path: out, message });
            }
            return Err(Error::TargetExited {
                name: record.name,
                pid: record.pid,
            });
        }
        if Instant::now() >= deadline {
            godray_control::cancel_trigger(&directory, id);
            let message = godray_vulkan::layer::read_failure(&out)?;
            godray_vulkan::layer::clear_failure(&out);
            if let Some(message) = message {
                return Err(Error::CaptureFailed { path: out, message });
            }
            return Err(Error::CaptureTimeout {
                target: record.name,
                seconds: args.timeout,
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn arm(args: ArmArgs) -> Result<String, Error> {
    let registry = godray_control::registry_directory();
    let (record, directory) = resolve_target(&registry, args.target.as_deref())?;
    match godray_control::read_status(&directory) {
        TargetState::Armed => Err(Error::Target(format!(
            "target {} is already armed",
            record.name
        ))),
        TargetState::Capturing => Err(Error::Target(format!(
            "target {} is already capturing",
            record.name
        ))),
        TargetState::Failed(message) => Err(Error::Target(format!(
            "target {} failed: {message}",
            record.name
        ))),
        TargetState::Captured => {
            godray_control::write_status(&directory, &TargetState::Armed).map_err(control_error)?;
            Ok(format!("arm {}\n", record.name))
        }
    }
}

pub fn targets() -> Result<String, Error> {
    cleanup_stale_spools();
    let registry = godray_control::registry_directory();
    let live = prune_dead(&registry)?;
    let mut out = String::new();
    for (record, directory) in &live {
        let state = godray_control::read_status(directory);
        let state_line = match &state {
            TargetState::Failed(message) => {
                format!("state failed message {}", crate::format::quote(message))
            }
            _ => format!("state {}", state.name()),
        };
        out.push_str(&format!(
            "target {} pid {} {} log {}\n",
            record.name,
            record.pid,
            state_line,
            record.log.display()
        ));
    }
    out.push_str(&format!("targets {}\n", live.len()));
    Ok(out)
}

fn cleanup_stale_spools() {
    godray_format::SpoolTarget::cleanup_stale_temporary(godray_control::process_alive);
}

fn cleanup_control_files(directory: &Path) {
    let _ = std::fs::remove_file(directory.join(godray_control::METADATA_FILE));
    let _ = std::fs::remove_file(directory.join(godray_control::STATUS_FILE));
    let _ = std::fs::remove_file(directory.join(godray_control::REQUEST_FILE));
    let _ = std::fs::remove_dir_all(directory.join("layer"));
    if let Ok(entries) = std::fs::read_dir(directory) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("result-")
                || (name.starts_with("claim-") && name.ends_with(".tmp"))
                || (name.starts_with("request-") && name.ends_with(".part"))
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

pub fn stop(args: StopArgs) -> Result<String, Error> {
    if args.timeout == 0 {
        return Err(Error::Target("stop timeout must be positive".to_owned()));
    }
    let registry = godray_control::registry_directory();
    let (record, directory) = match args.target.as_deref() {
        Some(name) => {
            godray_control::validate_name(name).map_err(Error::Target)?;
            let Some((record, directory)) = find_record(&registry, name)? else {
                return Err(Error::TargetUnknown {
                    name: name.to_owned(),
                });
            };
            (record, directory)
        }
        None => {
            let records = godray_control::list_targets(&registry).map_err(control_error)?;
            let live = records
                .iter()
                .filter(|record| target_alive(record))
                .cloned()
                .collect::<Vec<_>>();
            let fallback = if live.is_empty() { records } else { live };
            match fallback.len() {
                0 => return Err(Error::NoTargets),
                1 => {
                    let record = fallback.into_iter().next().expect("one target exists");
                    let directory = godray_control::target_directory(&registry, &record.name);
                    (record, directory)
                }
                _ => {
                    let names = fallback
                        .into_iter()
                        .map(|record| record.name)
                        .collect::<Vec<_>>()
                        .join(" ");
                    return Err(Error::MultipleTargets { names });
                }
            }
        }
    };
    if target_alive(&record) {
        godray_control::terminate_process_tree(record.pid, record.started, false)
            .map_err(Error::Target)?;
        let deadline = Instant::now() + Duration::from_secs(args.timeout);
        while target_alive(&record) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if target_alive(&record) {
            godray_control::terminate_process_tree(record.pid, record.started, true)
                .map_err(Error::Target)?;
            let forced = Instant::now() + Duration::from_secs(2);
            while target_alive(&record) && Instant::now() < forced {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        if target_alive(&record) {
            return Err(Error::Target(format!(
                "target {} pid {} did not exit",
                record.name, record.pid
            )));
        }
    } else {
        godray_control::terminate_process_tree(record.pid, record.started, true)
            .map_err(Error::Target)?;
    }
    cleanup_control_files(&directory);
    godray_format::SpoolTarget::cleanup_temporary_process(record.pid);
    cleanup_stale_spools();
    Ok(format!("stop {} pid {}\n", record.name, record.pid))
}
