use std::path::Path;

use lampas_core::{CaptureEnvironment, OperatingSystem};

use crate::{Command, Error, ReplayTargetArgs};

pub(crate) fn capture_path(command: &Command) -> Option<&Path> {
    match command {
        Command::Replay { capture, .. }
        | Command::Profile { capture, .. }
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
    if recorded.os != current.os || recorded.architecture != current.architecture {
        return false;
    }
    if recorded.os == OperatingSystem::Android {
        return true;
    }
    match (&recorded.machine, &current.machine) {
        (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
        (None, None) => true,
        _ => false,
    }
}

fn raw_environment(capture: &Path) -> Result<CaptureEnvironment, Error> {
    let mut file = lampas_format::RawFile::open(capture)?;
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

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    output: crate::OutputFormat,
) -> Result<Option<String>, Error> {
    let Some(capture) = capture_path(command) else {
        return Ok(None);
    };
    let target = target_args(command).expect("every replay command carries replay target options");
    let recorded = raw_environment(capture)?;
    let current = CaptureEnvironment::current();
    if same_environment(&recorded, &current) {
        return Ok(None);
    }
    if recorded.os == OperatingSystem::Android {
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
            output.json(),
        )
        .map(Some);
    }
    Err(Error::EnvironmentMismatch {
        recorded: recorded.describe(),
        current: current.describe(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use clap::Parser;
    use lampas_core::binary::Writer;
    use lampas_core::{Architecture, CaptureEnvironment, OperatingSystem};
    use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "lampas-replay-target-{name}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn fixture(directory: &Path, environment: Option<&CaptureEnvironment>) -> PathBuf {
        let path = directory.join("capture.lcap");
        let target = SpoolTarget::beside(&path);
        let mut objects = ChunkSpool::new(&target);
        if let Some(environment) = environment {
            let mut writer = Writer::new();
            environment.encode(&mut writer).unwrap();
            objects
                .push(
                    ids::CAPTURE_ENVIRONMENT,
                    Category::Metadata,
                    &writer.finish(),
                )
                .unwrap();
        }
        let contents = ChunkSpool::new(&target);
        let recordings = ChunkSpool::new(&target);
        let frames = ChunkSpool::new(&target);
        lampas_format::write(
            &path,
            lampas_core::GraphicsApi::Vulkan,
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
        path
    }

    fn command(arguments: &[&str]) -> Command {
        <crate::Arguments as Parser>::try_parse_from(arguments)
            .expect("test command parses")
            .into_command()
    }

    #[test]
    fn environment_match_requires_the_same_platform_architecture_and_machine() {
        let desktop = CaptureEnvironment {
            os: OperatingSystem::Windows,
            architecture: Architecture::X86_64,
            machine: Some("workstation".to_owned()),
            device: None,
        };
        assert!(same_environment(&desktop, &desktop));
        let other_machine = CaptureEnvironment {
            machine: Some("laptop".to_owned()),
            ..desktop.clone()
        };
        assert!(!same_environment(&desktop, &other_machine));
        let other_architecture = CaptureEnvironment {
            architecture: Architecture::AArch64,
            ..desktop.clone()
        };
        assert!(!same_environment(&desktop, &other_architecture));
        let other_os = CaptureEnvironment {
            os: OperatingSystem::Linux,
            ..desktop
        };
        assert!(!same_environment(&other_os, &other_machine));
        let android = CaptureEnvironment {
            os: OperatingSystem::Android,
            architecture: Architecture::AArch64,
            machine: None,
            device: Some(lampas_core::DeviceIdentity {
                serial: None,
                model: "ASUS_AI2205_B".to_owned(),
                build: "build".to_owned(),
                soc: "SM8550".to_owned(),
            }),
        };
        let worker = CaptureEnvironment {
            os: OperatingSystem::Android,
            architecture: Architecture::AArch64,
            machine: None,
            device: None,
        };
        assert!(same_environment(&android, &worker));
    }

    #[test]
    fn captures_without_environment_fail_before_replaying() {
        let directory = scratch("missing");
        let capture = fixture(&directory, None);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "replay", &capture_text]);
        let error = dispatch(&parsed, None, crate::OutputFormat::Text)
            .expect_err("missing environment must fail");
        assert!(
            error.to_string().contains("no capture environment record"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn foreign_desktop_environments_fail_before_replaying() {
        let directory = scratch("foreign");
        let current = CaptureEnvironment::current();
        let foreign_os = match current.os {
            OperatingSystem::Windows => OperatingSystem::Linux,
            _ => OperatingSystem::Windows,
        };
        let recorded = CaptureEnvironment {
            os: foreign_os,
            architecture: current.architecture,
            machine: None,
            device: None,
        };
        let capture = fixture(&directory, Some(&recorded));
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "replay", &capture_text]);
        match dispatch(&parsed, None, crate::OutputFormat::Text) {
            Err(Error::EnvironmentMismatch { recorded, .. }) => {
                assert!(recorded.contains(foreign_os.name()));
            }
            other => panic!("expected environment mismatch, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn content_and_stats_dispatch_only_when_event_replay_is_requested() {
        let directory = scratch("content-dispatch");
        let current = CaptureEnvironment::current();
        let foreign_os = match current.os {
            OperatingSystem::Windows => OperatingSystem::Linux,
            _ => OperatingSystem::Windows,
        };
        let recorded = CaptureEnvironment {
            os: foreign_os,
            architecture: current.architecture,
            machine: None,
            device: None,
        };
        let capture = fixture(&directory, Some(&recorded));
        let capture_text = capture.display().to_string();
        for arguments in [
            vec!["lampas", "content", &capture_text, "--out", "out.raw"],
            vec!["lampas", "stats", &capture_text],
            vec![
                "lampas",
                "texel",
                &capture_text,
                "--resource",
                "1",
                "--x",
                "0",
                "--y",
                "0",
            ],
            vec!["lampas", "usage", &capture_text, "1"],
            vec!["lampas", "flow", &capture_text, "--resource", "1"],
            vec![
                "lampas",
                "buffer",
                &capture_text,
                "--resource",
                "1",
                "--format",
                "f32",
            ],
        ] {
            let parsed = command(&arguments);
            assert!(
                dispatch(&parsed, None, crate::OutputFormat::Text)
                    .unwrap()
                    .is_none()
            );
        }
        for arguments in [
            vec![
                "lampas",
                "content",
                &capture_text,
                "--event",
                "4",
                "--out",
                "out.raw",
            ],
            vec![
                "lampas",
                "stats",
                &capture_text,
                "--event",
                "4",
                "--device",
                "serial",
            ],
            vec![
                "lampas",
                "texel",
                &capture_text,
                "--resource",
                "1",
                "--x",
                "0",
                "--y",
                "0",
                "--event",
                "4",
                "--device",
                "serial",
            ],
            vec![
                "lampas",
                "buffer",
                &capture_text,
                "--resource",
                "1",
                "--format",
                "f32",
                "--event",
                "4",
                "--device",
                "serial",
            ],
            vec![
                "lampas",
                "instrumentation",
                &capture_text,
                "--event",
                "4",
                "--stage",
                "fragment",
                "--device",
                "serial",
            ],
            vec![
                "lampas",
                "usage",
                &capture_text,
                "1",
                "--dynamic",
                "--device",
                "serial",
            ],
            vec![
                "lampas",
                "flow",
                &capture_text,
                "--resource",
                "1",
                "--dynamic",
                "--device",
                "serial",
            ],
        ] {
            let parsed = command(&arguments);
            match dispatch(&parsed, None, crate::OutputFormat::Text) {
                Err(Error::EnvironmentMismatch { recorded, .. }) => {
                    assert!(recorded.contains(foreign_os.name()));
                }
                other => panic!("expected environment mismatch, got {other:?}"),
            }
        }
        let parsed = command(&["lampas", "instrumentation", &capture_text]);
        assert!(
            dispatch(&parsed, None, crate::OutputFormat::Text)
                .unwrap()
                .is_none()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn non_replay_commands_do_not_require_the_capture_environment() {
        let directory = scratch("command");
        let capture = fixture(
            &directory,
            Some(&CaptureEnvironment {
                os: OperatingSystem::Android,
                architecture: Architecture::AArch64,
                machine: None,
                device: None,
            }),
        );
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "summary", &capture_text]);
        assert!(
            dispatch(&parsed, None, crate::OutputFormat::Text)
                .unwrap()
                .is_none()
        );
        let _ = std::fs::remove_dir_all(directory);
    }
}
