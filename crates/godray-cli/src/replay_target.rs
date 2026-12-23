use std::path::Path;

use godray_core::{CaptureEnvironment, OperatingSystem};

use crate::{Command, Error, ReplayTargetArgs};

pub(crate) fn capture_path(command: &Command) -> Option<&Path> {
    match command {
        Command::Replay { capture, .. }
        | Command::Profile { capture, .. }
        | Command::Overdraw { capture, .. }
        | Command::Geometry { capture, .. }
        | Command::Acceleration { capture, .. }
        | Command::History { capture, .. }
        | Command::Trace { capture, .. }
        | Command::Messages { capture, .. }
        | Command::Constants { capture, .. }
        | Command::Minimize { capture, .. } => Some(capture),
        Command::Content {
            capture,
            event: Some(_),
            ..
        }
        | Command::Stats {
            capture,
            event: Some(_),
            ..
        }
        | Command::Texel {
            capture,
            event: Some(_),
            ..
        } => Some(capture),
        Command::Buffer(arguments) if arguments.event.is_some() => Some(&arguments.capture),
        Command::Instrumentation {
            capture,
            event: Some(_),
            ..
        } => Some(capture),
        Command::Usage {
            capture,
            dynamic: true,
            ..
        }
        | Command::Flow {
            capture,
            dynamic: true,
            ..
        } => Some(capture),
        _ => None,
    }
}

fn target_args(command: &Command) -> Option<&ReplayTargetArgs> {
    match command {
        Command::Replay { target, .. }
        | Command::Profile { target, .. }
        | Command::Overdraw { target, .. }
        | Command::Geometry { target, .. }
        | Command::Acceleration { target, .. }
        | Command::History { target, .. }
        | Command::Trace { target, .. }
        | Command::Messages { target, .. }
        | Command::Constants { target, .. }
        | Command::Minimize { target, .. }
        | Command::Content { target, .. }
        | Command::Stats { target, .. }
        | Command::Texel { target, .. }
        | Command::Instrumentation { target, .. }
        | Command::Usage { target, .. }
        | Command::Flow { target, .. } => Some(target),
        Command::Buffer(arguments) => Some(&arguments.target),
        _ => None,
    }
}

fn same_environment(recorded: &CaptureEnvironment, current: &CaptureEnvironment) -> bool {
    recorded.os == current.os && recorded.architecture == current.architecture
}

fn raw_environment(capture: &Path) -> Result<CaptureEnvironment, Error> {
    let mut file = godray_format::RawFile::open(capture)?;
    Ok(file.capture_environment()?)
}

pub(crate) fn ensure_local(capture: &Path) -> Result<(), Error> {
    let recorded = raw_environment(capture)?;
    let current = CaptureEnvironment::current();
    if same_environment(&recorded, &current) {
        return Ok(());
    }
    Err(Error::EnvironmentMismatch {
        recorded: recorded.describe(),
        current: current.describe(),
    })
}

pub(crate) fn dispatch(command: &Command, frame: Option<u32>) -> Result<Option<String>, Error> {
    let Some(capture) = capture_path(command) else {
        return Ok(None);
    };
    let target = target_args(command).expect("every replay command carries replay target options");
    let recorded = raw_environment(capture)?;
    let current = CaptureEnvironment::current();
    if recorded.os == OperatingSystem::Android {
        if same_environment(&recorded, &current) {
            return Ok(None);
        }
        if target.remote.is_some() {
            return Err(Error::Forward(
                "Android captures replay through ADB; use --device instead of --remote".to_owned(),
            ));
        }
        let adb = crate::adb::resolve_executable(target.adb.as_deref())?;
        let requested = target
            .device
            .clone()
            .or_else(|| std::env::var(crate::adb::ANDROID_DEVICE_ENV).ok());
        let mut transport = crate::adb::ProcessTransport::new(adb);
        return crate::android_replay::execute_with_transport(
            &mut transport,
            &recorded,
            command,
            frame,
            requested.as_deref(),
        )
        .map(Some);
    }
    if let Some(remote) = crate::desktop_replay::requested(target) {
        return crate::desktop_replay::execute(&recorded, command, frame, &remote, target)
            .map(Some);
    }
    if same_environment(&recorded, &current) {
        return Ok(None);
    }
    Err(Error::EnvironmentMismatch {
        recorded: recorded.describe(),
        current: current.describe(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use godray_core::{Architecture, OperatingSystem};

    #[test]
    fn replay_environment_depends_only_on_platform_and_architecture() {
        let recorded = CaptureEnvironment {
            os: OperatingSystem::Windows,
            architecture: Architecture::X86_64,
            machine: Some("workstation-a".to_owned()),
            device: None,
        };
        let machine_changed = CaptureEnvironment {
            machine: Some("workstation-b".to_owned()),
            ..recorded.clone()
        };
        let architecture_changed = CaptureEnvironment {
            architecture: Architecture::AArch64,
            ..recorded.clone()
        };
        let os_changed = CaptureEnvironment {
            os: OperatingSystem::Linux,
            ..recorded.clone()
        };
        assert!(same_environment(&recorded, &machine_changed));
        assert!(!same_environment(&recorded, &architecture_changed));
        assert!(!same_environment(&recorded, &os_changed));
    }
}
