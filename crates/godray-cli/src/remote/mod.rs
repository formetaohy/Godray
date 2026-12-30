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

fn check_environment(
    environment: &CaptureEnvironment,
    recorded: &CaptureEnvironment,
    host: &Host,
) -> Result<(), Error> {
    if environment.os != recorded.os || environment.architecture != recorded.architecture {
        return Err(Error::RemoteEnvironment {
            recorded: recorded.describe(),
            target: host.destination().to_owned(),
            remote: environment.describe(),
        });
    }
    Ok(())
}

pub(crate) fn forward(
    host: &Host,
    plan: Plan,
    recorded: Option<&CaptureEnvironment>,
) -> Result<String, Error> {
    if let Some(recorded) = recorded {
        let environment = host.probe()?;
        check_environment(&environment, recorded, host)?;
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
    fn remote_environment_is_negotiated() {
        let recorded = capture_environment();
        check_environment(&recorded, &recorded, &host()).unwrap();
        let wrong = CaptureEnvironment {
            architecture: Architecture::AArch64,
            device: Some(DeviceIdentity {
                serial: None,
                model: "phone".to_owned(),
                build: String::new(),
                soc: String::new(),
            }),
            ..recorded.clone()
        };
        assert!(matches!(
            check_environment(&wrong, &recorded, &host()).unwrap_err(),
            Error::RemoteEnvironment { .. }
        ));
    }
}
