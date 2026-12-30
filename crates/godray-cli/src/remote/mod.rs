mod client;
mod protocol;
mod relay;
mod replay;
mod target;

use std::path::PathBuf;

use godray_core::CaptureEnvironment;

use crate::Error;
use crate::args::RemoteArgs;
use crate::forward::{Plan, substitute};

pub(crate) use client::Host;
pub(crate) use relay::serve;
pub(crate) use target::dispatch as dispatch_target;

const REMOTE_ENV: &str = "GODRAY_REMOTE";
const SSH_ENV: &str = "GODRAY_SSH";
const REMOTE_GODRAY_ENV: &str = "GODRAY_REMOTE_GODRAY";

fn resolve_ssh(args: &RemoteArgs) -> PathBuf {
    if let Some(path) = &args.ssh {
        return path.clone();
    }
    if let Some(value) = std::env::var_os(SSH_ENV).filter(|value| !value.is_empty()) {
        return PathBuf::from(value);
    }
    PathBuf::from(if cfg!(windows) { "ssh.exe" } else { "ssh" })
}

fn resolve_godray(args: &RemoteArgs) -> Result<String, Error> {
    let command = args
        .remote_godray
        .clone()
        .or_else(|| {
            std::env::var(REMOTE_GODRAY_ENV)
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "godray".to_owned());
    if command.trim().is_empty() {
        return Err(Error::Forward(
            "remote godray command must not be empty".to_owned(),
        ));
    }
    Ok(command)
}

pub(crate) fn resolve(args: &RemoteArgs) -> Result<Option<Host>, Error> {
    let destination = args.remote.clone().or_else(|| {
        std::env::var(REMOTE_ENV)
            .ok()
            .filter(|value| !value.trim().is_empty())
    });
    let Some(destination) = destination else {
        return Ok(None);
    };
    let destination = destination.trim();
    if destination.is_empty() {
        return Err(Error::Forward(
            "remote SSH destination must not be empty".to_owned(),
        ));
    }
    Ok(Some(Host {
        ssh: resolve_ssh(args),
        destination: destination.to_owned(),
        godray: resolve_godray(args)?,
    }))
}

fn check_version(version: &str, host: &Host) -> Result<(), Error> {
    let remote = semver::Version::parse(version).ok();
    let local = semver::Version::parse(godray_core::VERSION).ok();
    let destination = host.destination();
    match (local, remote) {
        (Some(local), Some(remote)) => {
            if local.major != remote.major || local.minor != remote.minor {
                return Err(Error::Forward(format!(
                    "remote host {destination} runs godray {version}, but this host runs {}; install compatible versions",
                    godray_core::VERSION
                )));
            }
            if local.patch != remote.patch {
                crate::note(format!(
                    "remote host {destination} runs godray {version}, this host runs {}",
                    godray_core::VERSION
                ));
            }
        }
        _ if version != godray_core::VERSION => {
            return Err(Error::Forward(format!(
                "remote host {destination} runs godray {version}, but this host runs {}; install matching versions",
                godray_core::VERSION
            )));
        }
        _ => {}
    }
    Ok(())
}

fn check_environment(
    info: &client::RemoteInfo,
    recorded: &CaptureEnvironment,
    host: &Host,
) -> Result<(), Error> {
    if info.environment.os != recorded.os || info.environment.architecture != recorded.architecture
    {
        return Err(Error::RemoteEnvironment {
            recorded: recorded.describe(),
            target: host.destination().to_owned(),
            remote: info.environment.describe(),
        });
    }
    Ok(())
}

pub(crate) fn forward(
    host: &Host,
    plan: Plan,
    recorded: Option<&CaptureEnvironment>,
) -> Result<String, Error> {
    let info = host.probe()?;
    check_version(&info.version, host)?;
    if let Some(recorded) = recorded {
        check_environment(&info, recorded, host)?;
    }
    for pull in &plan.pulls {
        if !pull.force && pull.host.exists() {
            return Err(Error::DestinationExists {
                path: pull.host.clone(),
            });
        }
    }
    let outcome = host.run(&plan)?;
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
            "remote command on {} exited with status {}",
            host.destination(),
            outcome.status
        );
    }
    Err(Error::Remote {
        message,
        code: outcome.status,
    }
    .with_output(stdout))
}

pub(crate) fn dispatch_replay(
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    args: &RemoteArgs,
) -> Result<Option<String>, Error> {
    let Some(host) = resolve(args)? else {
        return Ok(None);
    };
    replay::execute(recorded, command, frame, &host).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use godray_core::{Architecture, DeviceIdentity};

    fn capture_environment() -> CaptureEnvironment {
        CaptureEnvironment {
            os: godray_core::OperatingSystem::Windows,
            architecture: Architecture::X86_64,
            machine: None,
            device: None,
        }
    }

    fn host() -> Host {
        Host {
            ssh: PathBuf::from("ssh"),
            destination: "host".to_owned(),
            godray: "godray".to_owned(),
        }
    }

    #[test]
    fn remote_environment_and_version_are_negotiated() {
        let recorded = capture_environment();
        let info = client::RemoteInfo {
            version: godray_core::VERSION.to_owned(),
            environment: recorded.clone(),
        };
        check_version(&info.version, &host()).unwrap();
        check_environment(&info, &recorded, &host()).unwrap();
        let wrong = client::RemoteInfo {
            version: godray_core::VERSION.to_owned(),
            environment: CaptureEnvironment {
                architecture: Architecture::AArch64,
                device: Some(DeviceIdentity {
                    serial: None,
                    model: "phone".to_owned(),
                    build: String::new(),
                    soc: String::new(),
                }),
                ..recorded.clone()
            },
        };
        assert!(matches!(
            check_environment(&wrong, &recorded, &host()).unwrap_err(),
            Error::RemoteEnvironment { .. }
        ));
        let old = client::RemoteInfo {
            version: "0.2.9".to_owned(),
            environment: recorded.clone(),
        };
        assert!(check_version(&old.version, &host()).is_err());
    }
}
