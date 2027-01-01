use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::args::CaptureApi;
use crate::forward::{Builder, Plan, RemoteLayout};
use crate::{Command, Error};

use super::Host;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

enum Prepared {
    Plain(Plan),
    Capture {
        plan: Plan,
        out: PathBuf,
        pdb_dir: Vec<PathBuf>,
    },
}

fn token() -> String {
    format!(
        "t{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )
}

fn launch_plan(
    name: Option<&str>,
    apis: Option<&[CaptureApi]>,
    log: Option<&Path>,
    validate: bool,
    program: &[OsString],
) -> Result<Plan, Error> {
    let mut builder = Builder::new(&token(), RemoteLayout::Relay);
    builder.arg("launch");
    builder.value("--name", name);
    if let Some(apis) = apis {
        builder.arg("--apis");
        builder.arg(
            apis.iter()
                .map(|api| api.name())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if let Some(log) = log {
        builder.arg("--log");
        builder.arg(log.display().to_string());
    }
    builder.flag(validate, "--validate");
    builder.arg("--");
    for argument in program {
        let text = argument.to_str().ok_or_else(|| {
            Error::Forward(format!(
                "remote launch argument {argument:?} is not valid UTF-8"
            ))
        })?;
        builder.arg(text);
    }
    Ok(builder.build())
}

fn capture_plan(
    out: &Path,
    target: Option<&str>,
    api: Option<CaptureApi>,
    skip: u32,
    frames: u32,
    timeout: u64,
    max_bytes: Option<u64>,
) -> Plan {
    let mut builder = Builder::new(&token(), RemoteLayout::Relay);
    builder.arg("capture");
    builder.value("--target", target);
    let remote_out = builder.output(out, false);
    builder.arg("--out");
    builder.arg(remote_out);
    builder.value("--api", api.map(CaptureApi::name));
    builder.arg("--skip");
    builder.arg(skip.to_string());
    builder.arg("--frames");
    builder.arg(frames.to_string());
    builder.arg("--timeout");
    builder.arg(timeout.to_string());
    builder.value("--max-bytes", max_bytes);
    builder.build()
}

fn prepare(command: &Command) -> Result<Option<(Host, Prepared)>, Error> {
    match command {
        Command::Launch {
            name,
            apis,
            log,
            validate,
            program,
            remote,
        } => {
            let Some(host) = super::resolve(remote)? else {
                return Ok(None);
            };
            let plan = launch_plan(
                name.as_deref(),
                apis.as_deref(),
                log.as_deref(),
                *validate,
                program,
            )?;
            Ok(Some((host, Prepared::Plain(plan))))
        }
        Command::Arm { target, remote } => {
            let Some(host) = super::resolve(remote)? else {
                return Ok(None);
            };
            let mut builder = Builder::new(&token(), RemoteLayout::Relay);
            builder.arg("arm");
            builder.value("--target", target.as_deref());
            Ok(Some((host, Prepared::Plain(builder.build()))))
        }
        Command::Capture {
            target,
            out,
            api,
            skip,
            frames,
            timeout,
            max_bytes,
            debug,
            remote,
        } => {
            let Some(host) = super::resolve(remote)? else {
                return Ok(None);
            };
            let out = match out {
                Some(path) => path.clone(),
                None => PathBuf::from(format!(
                    "capture-{}.godray",
                    crate::launcher::unix_seconds()
                )),
            };
            let out = crate::launcher::absolute(&out)?;
            if out.exists() {
                return Err(Error::DestinationExists { path: out });
            }
            let plan = capture_plan(
                &out,
                target.as_deref(),
                *api,
                *skip,
                *frames,
                *timeout,
                *max_bytes,
            );
            Ok(Some((
                host,
                Prepared::Capture {
                    plan,
                    out,
                    pdb_dir: debug.pdb_dir.clone(),
                },
            )))
        }
        Command::Targets { remote } => {
            let Some(host) = super::resolve(remote)? else {
                return Ok(None);
            };
            let mut builder = Builder::new(&token(), RemoteLayout::Relay);
            builder.arg("targets");
            Ok(Some((host, Prepared::Plain(builder.build()))))
        }
        Command::Stop {
            target,
            timeout,
            remote,
        } => {
            let Some(host) = super::resolve(remote)? else {
                return Ok(None);
            };
            let mut builder = Builder::new(&token(), RemoteLayout::Relay);
            builder.arg("stop");
            builder.value("--target", target.as_deref());
            builder.arg("--timeout");
            builder.arg(timeout.to_string());
            Ok(Some((host, Prepared::Plain(builder.build()))))
        }
        _ => Ok(None),
    }
}

pub(crate) fn dispatch(command: &Command) -> Result<Option<String>, Error> {
    let Some((host, prepared)) = prepare(command)? else {
        return Ok(None);
    };
    match prepared {
        Prepared::Plain(plan) => super::forward(&host, plan, None).map(Some),
        Prepared::Capture { plan, out, pdb_dir } => {
            let output = match super::forward(&host, plan, None) {
                Ok(output) => output,
                Err(error) => {
                    let _ = std::fs::remove_file(&out);
                    return Err(error);
                }
            };
            godray_vulkan::layer::clear_failure(&out);
            crate::launcher::confirm_capture(&out)?;
            if !pdb_dir.is_empty() {
                godray_direct3d::debug::embed_in_capture(&out, &pdb_dir)?;
            }
            Ok(Some(output))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(arguments: &[&str]) -> Command {
        crate::Arguments::try_parse_from(arguments)
            .expect("test arguments must parse")
            .command
    }

    fn temporary(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "godray-remote-target-{}-{}-{name}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn launch_forwards_program_options_and_arguments() {
        let command = parse(&[
            "godray",
            "launch",
            "--remote",
            "buildbox",
            "--name",
            "app",
            "--apis",
            "vulkan,direct3d",
            "--log",
            "run.log",
            "--validate",
            "--",
            "/opt/app",
            "--windowed",
            "value",
        ]);
        let (host, prepared) = prepare(&command).unwrap().unwrap();
        assert_eq!(host.destination(), "buildbox");
        let Prepared::Plain(plan) = prepared else {
            panic!("launch must forward a plain plan");
        };
        assert_eq!(
            plan.arguments,
            [
                "launch",
                "--name",
                "app",
                "--apis",
                "vulkan,direct3d",
                "--log",
                "run.log",
                "--validate",
                "--",
                "/opt/app",
                "--windowed",
                "value",
            ]
        );
        assert!(plan.uploads.is_empty());
        assert!(plan.pulls.is_empty());
        assert!(plan.directories.is_empty());
    }

    #[test]
    fn capture_pulls_the_capture_to_the_local_output_path() {
        let directory = temporary("capture");
        let out = directory.join("frame.godray");
        let pdb = directory.join("symbols");
        let out_text = out.to_str().unwrap();
        let pdb_text = pdb.to_str().unwrap();
        let command = parse(&[
            "godray",
            "capture",
            "--remote",
            "buildbox",
            "--target",
            "app",
            "--out",
            out_text,
            "--api",
            "vulkan",
            "--skip",
            "2",
            "--frames",
            "3",
            "--timeout",
            "9",
            "--max-bytes",
            "1000",
            "--pdb-dir",
            pdb_text,
        ]);
        let (_, prepared) = prepare(&command).unwrap().unwrap();
        let Prepared::Capture {
            plan,
            out: local_out,
            pdb_dir,
        } = prepared
        else {
            panic!("capture must pull the capture");
        };
        assert_eq!(local_out, out);
        assert_eq!(pdb_dir, [pdb]);
        assert_eq!(plan.pulls.len(), 1);
        let pull = &plan.pulls[0];
        assert_eq!(pull.host, out);
        assert!(!pull.force);
        assert_eq!(
            plan.arguments,
            [
                "capture",
                "--target",
                "app",
                "--out",
                &pull.remote,
                "--api",
                "vulkan",
                "--skip",
                "2",
                "--frames",
                "3",
                "--timeout",
                "9",
                "--max-bytes",
                "1000",
            ]
        );
        assert!(
            plan.replacements
                .contains(&(pull.remote.clone(), out.display().to_string()))
        );
        assert!(plan.uploads.is_empty());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn capture_rejects_an_existing_local_destination() {
        let directory = temporary("existing");
        let out = directory.join("frame.godray");
        std::fs::write(&out, b"existing").unwrap();
        let out_text = out.to_str().unwrap();
        let command = parse(&[
            "godray", "capture", "--remote", "buildbox", "--out", out_text,
        ]);
        let error = prepare(&command).err().unwrap();
        assert!(matches!(error, Error::DestinationExists { .. }));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn target_control_commands_forward_to_the_remote_host() {
        let (_, prepared) = prepare(&parse(&[
            "godray", "arm", "--remote", "buildbox", "--target", "app",
        ]))
        .unwrap()
        .unwrap();
        let Prepared::Plain(plan) = prepared else {
            panic!("arm must forward a plain plan");
        };
        assert_eq!(plan.arguments, ["arm", "--target", "app"]);

        let (_, prepared) = prepare(&parse(&["godray", "targets", "--remote", "buildbox"]))
            .unwrap()
            .unwrap();
        let Prepared::Plain(plan) = prepared else {
            panic!("targets must forward a plain plan");
        };
        assert_eq!(plan.arguments, ["targets"]);

        let (_, prepared) = prepare(&parse(&[
            "godray",
            "stop",
            "--remote",
            "buildbox",
            "--target",
            "app",
            "--timeout",
            "7",
        ]))
        .unwrap()
        .unwrap();
        let Prepared::Plain(plan) = prepared else {
            panic!("stop must forward a plain plan");
        };
        assert_eq!(
            plan.arguments,
            ["stop", "--target", "app", "--timeout", "7"]
        );
    }
}
