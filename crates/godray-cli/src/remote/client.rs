use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitStatus, Stdio};

use godray_core::CaptureEnvironment;

use crate::Error;
use crate::forward::Plan;

use super::protocol::{
    OP_PROBE, OP_RUN, copy_exact, decode_environment, read_bool, read_bytes, read_count, read_i32,
    read_protocol_header, read_string, read_u64, validate_marker, write_bool,
    write_protocol_header, write_string, write_u8, write_u32, write_u64,
};

const COPY_BUFFER_BYTES: usize = 64 << 10;

pub(crate) struct Host {
    pub(super) ssh: PathBuf,
    pub(super) destination: String,
    pub(super) godray: String,
}

impl Host {
    pub(crate) fn destination(&self) -> &str {
        &self.destination
    }

    fn command(&self) -> ProcessCommand {
        let mut command = ProcessCommand::new(&self.ssh);
        command
            .args(["-o", "BatchMode=yes"])
            .arg(&self.destination)
            .arg(format!("{} relay", self.godray))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    pub(crate) fn probe(&self) -> Result<RemoteInfo, Error> {
        let mut child = self.command().spawn().map_err(|error| {
            Error::Forward(format!("cannot run {}: {error}", self.ssh.display()))
        })?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Forward("SSH probe stdin is unavailable".to_owned()))?;
        let write_result = (|| -> Result<(), Error> {
            write_protocol_header(&mut stdin)?;
            write_u8(&mut stdin, OP_PROBE)?;
            stdin.flush()?;
            Ok(())
        })();
        drop(stdin);
        let output = child.wait_with_output()?;
        if let Err(error) = write_result {
            return Err(transport_error(error, &output.stderr, output.status));
        }
        let parsed = (|| -> Result<RemoteInfo, Error> {
            let mut cursor = std::io::Cursor::new(output.stdout.as_slice());
            read_protocol_header(&mut cursor)?;
            let version = read_string(&mut cursor)?;
            let environment = decode_environment(&read_bytes(&mut cursor)?)?;
            if cursor.position() as usize != output.stdout.len() {
                return Err(Error::Forward(
                    "relay protocol: trailing bytes in the probe response".to_owned(),
                ));
            }
            Ok(RemoteInfo {
                version,
                environment,
            })
        })();
        match parsed {
            Ok(info) if output.status.success() => Ok(info),
            Ok(_) => Err(transport_error(
                Error::Forward("remote relay probe failed".to_owned()),
                &output.stderr,
                output.status,
            )),
            Err(error) => Err(transport_error(error, &output.stderr, output.status)),
        }
    }

    pub(crate) fn run(&self, plan: &Plan) -> Result<Outcome, Error> {
        let lengths = upload_lengths(plan)?;
        let mut child = self.command().spawn().map_err(|error| {
            Error::Forward(format!("cannot run {}: {error}", self.ssh.display()))
        })?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Forward("SSH stdin is unavailable".to_owned()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Forward("SSH stdout is unavailable".to_owned()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::Forward("SSH stderr is unavailable".to_owned()))?;
        let stderr_thread = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let mut stderr = stderr;
            let _ = stderr.read_to_end(&mut bytes);
            bytes
        });
        let write_result = write_request(plan, &lengths, &mut stdin);
        drop(stdin);
        let read_result = match &write_result {
            Ok(()) => read_response(&mut stdout, plan),
            Err(_) => {
                let mut scratch = Vec::new();
                let _ = stdout.read_to_end(&mut scratch);
                Ok(Outcome::default())
            }
        };
        let ssh_stderr = stderr_thread.join().unwrap_or_default();
        let status = child.wait()?;
        write_result?;
        let outcome = match read_result {
            Ok(outcome) => outcome,
            Err(error) => return Err(transport_error(error, &ssh_stderr, status)),
        };
        if !status.success() {
            return Err(transport_error(
                Error::Forward("remote relay exited with an error".to_owned()),
                &ssh_stderr,
                status,
            ));
        }
        Ok(outcome)
    }
}

pub(crate) struct RemoteInfo {
    pub(crate) version: String,
    pub(crate) environment: CaptureEnvironment,
}

#[derive(Debug)]
pub(crate) struct Outcome {
    pub(crate) status: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Default for Outcome {
    fn default() -> Self {
        Self {
            status: 1,
            stdout: String::new(),
            stderr: String::new(),
        }
    }
}

fn upload_lengths(plan: &Plan) -> Result<Vec<u64>, Error> {
    plan.uploads
        .iter()
        .map(|upload| {
            let metadata = fs::metadata(&upload.host)?;
            if !metadata.is_file() {
                return Err(Error::Forward(format!(
                    "replay input {} is not a file",
                    upload.host.display()
                )));
            }
            Ok(metadata.len())
        })
        .collect()
}

fn workspace(plan: &Plan) -> bool {
    !plan.uploads.is_empty() || !plan.pulls.is_empty() || !plan.directories.is_empty()
}

fn write_request(plan: &Plan, lengths: &[u64], stdin: &mut impl Write) -> Result<(), Error> {
    write_protocol_header(stdin)?;
    write_u8(stdin, OP_RUN)?;
    write_bool(stdin, workspace(plan))?;
    write_u32(
        stdin,
        u32::try_from(plan.arguments.len())
            .map_err(|_| Error::Forward("relay arguments exceed the protocol limit".to_owned()))?,
    )?;
    for argument in &plan.arguments {
        write_string(stdin, argument)?;
    }
    write_u32(
        stdin,
        u32::try_from(plan.uploads.len())
            .map_err(|_| Error::Forward("relay uploads exceed the protocol limit".to_owned()))?,
    )?;
    for (upload, length) in plan.uploads.iter().zip(lengths) {
        validate_marker(&upload.remote)?;
        write_string(stdin, &upload.remote)?;
        write_u64(stdin, *length)?;
    }
    write_u32(
        stdin,
        u32::try_from(plan.pulls.len())
            .map_err(|_| Error::Forward("relay outputs exceed the protocol limit".to_owned()))?,
    )?;
    for pull in &plan.pulls {
        validate_marker(&pull.remote)?;
        write_string(stdin, &pull.remote)?;
    }
    write_u32(
        stdin,
        u32::try_from(plan.directories.len()).map_err(|_| {
            Error::Forward("relay output directories exceed the protocol limit".to_owned())
        })?,
    )?;
    for directory in &plan.directories {
        validate_marker(&directory.remote)?;
        write_string(stdin, &directory.remote)?;
    }
    let mut buffer = vec![0u8; COPY_BUFFER_BYTES];
    for (upload, length) in plan.uploads.iter().zip(lengths) {
        let mut file = File::open(&upload.host)?;
        let mut remaining = *length;
        while remaining > 0 {
            let count =
                usize::try_from(remaining.min(buffer.len() as u64)).expect("copy chunk fits usize");
            file.read_exact(&mut buffer[..count])?;
            stdin.write_all(&buffer[..count])?;
            remaining -= count as u64;
        }
    }
    stdin.flush()?;
    Ok(())
}

fn part_path(host: &Path) -> PathBuf {
    let mut path = host.as_os_str().to_owned();
    path.push(format!(".{}.part", std::process::id()));
    PathBuf::from(path)
}

fn commit_temp(temporary: &Path, host: &Path, force: bool) -> Result<(), Error> {
    if force {
        let _ = fs::remove_file(host);
    } else if host.exists() {
        let _ = fs::remove_file(temporary);
        return Err(Error::DestinationExists {
            path: host.to_path_buf(),
        });
    }
    if let Err(error) = fs::rename(temporary, host) {
        let _ = fs::remove_file(temporary);
        return Err(error.into());
    }
    Ok(())
}

fn receive_file(
    reader: &mut impl Read,
    length: u64,
    destination: &Path,
    force: bool,
    buffer: &mut [u8],
) -> Result<(), Error> {
    let temporary = part_path(destination);
    let _ = fs::remove_file(&temporary);
    let result = (|| -> Result<(), Error> {
        let mut file = File::create(&temporary)?;
        copy_exact(reader, &mut file, length, buffer)?;
        file.flush()?;
        drop(file);
        commit_temp(&temporary, destination, force)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn read_response(reader: &mut impl Read, plan: &Plan) -> Result<Outcome, Error> {
    read_protocol_header(reader)?;
    let status = read_i32(reader)?;
    let stdout = String::from_utf8_lossy(&read_bytes(reader)?).into_owned();
    let stderr = String::from_utf8_lossy(&read_bytes(reader)?).into_owned();
    let mut buffer = vec![0u8; COPY_BUFFER_BYTES];
    let output_count = read_count(reader)?;
    if output_count != plan.pulls.len() {
        return Err(Error::Forward(
            "relay protocol: output count does not match the request".to_owned(),
        ));
    }
    for pull in &plan.pulls {
        if !read_bool(reader)? {
            continue;
        }
        let length = read_u64(reader)?;
        receive_file(reader, length, &pull.host, pull.force, &mut buffer)?;
    }
    let directory_count = read_count(reader)?;
    if directory_count != plan.directories.len() {
        return Err(Error::Forward(
            "relay protocol: directory count does not match the request".to_owned(),
        ));
    }
    for directory in &plan.directories {
        if !read_bool(reader)? {
            continue;
        }
        let count = read_count(reader)?;
        if count == 0 {
            continue;
        }
        fs::create_dir_all(&directory.host)?;
        for _ in 0..count {
            let name = read_string(reader)?;
            if name.contains('/')
                || name.contains('\\')
                || name == "."
                || name == ".."
                || name.contains('\0')
            {
                return Err(Error::Forward(format!(
                    "remote output directory returned an invalid file name {name:?}"
                )));
            }
            let length = read_u64(reader)?;
            let destination = directory.host.join(&name);
            receive_file(reader, length, &destination, directory.force, &mut buffer)?;
        }
    }
    let mut extra = [0u8; 1];
    let read = reader.read(&mut extra).map_err(|error| {
        Error::Forward(format!("relay protocol: cannot read response end: {error}"))
    })?;
    if read != 0 {
        return Err(Error::Forward(
            "relay protocol: trailing bytes in the response".to_owned(),
        ));
    }
    Ok(Outcome {
        status,
        stdout,
        stderr,
    })
}

fn describe_exit(status: ExitStatus) -> String {
    status
        .code()
        .map_or_else(|| status.to_string(), |code| format!("exit status {code}"))
}

fn transport_error(error: Error, ssh_stderr: &[u8], status: ExitStatus) -> Error {
    let detail = String::from_utf8_lossy(ssh_stderr).trim().to_owned();
    let message = match error {
        Error::Forward(message) => message,
        other => format!("remote transport failed: {other}"),
    };
    let message = if detail.is_empty() {
        format!("{message} ({})", describe_exit(status))
    } else {
        format!("{message}: {detail}")
    };
    Error::Forward(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forward::{DirectoryPull, Pull, RemoteLayout, substitute};
    use crate::remote::protocol::{
        write_bytes, write_i32, write_string, write_u8, write_u32, write_u64,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn write_capture(path: &Path) {
        use godray_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
        use godray_model::Record;

        let target = SpoolTarget::beside(path);
        let mut objects = ChunkSpool::new(&target);
        let environment = Record::CaptureEnvironment(CaptureEnvironment::current());
        objects
            .push(
                environment.chunk_id(),
                environment.category(),
                &environment.encode().unwrap(),
            )
            .unwrap();
        let contents = ChunkSpool::new(&target);
        let recordings = ChunkSpool::new(&target);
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
        godray_format::write(
            path,
            godray_core::GraphicsApi::Vulkan,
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
    }

    #[test]
    fn request_round_trip_executes_remote_command_and_substitutes_paths() {
        let directory = std::env::temp_dir().join(format!(
            "godray-remote-client-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let capture = directory.join("capture.dray");
        write_capture(&capture);
        use clap::Parser;
        let arguments = crate::Arguments::try_parse_from([
            "godray",
            "geometry",
            capture.to_str().unwrap(),
            "999",
        ])
        .unwrap();
        let plan =
            crate::forward::Plan::of(&arguments.command, None, "roundtrip", RemoteLayout::Relay)
                .unwrap();
        let lengths = upload_lengths(&plan).unwrap();
        let mut request = Vec::new();
        write_request(&plan, &lengths, &mut request).unwrap();
        let mut response = Vec::new();
        crate::remote::relay::serve_io(&mut request.as_slice(), &mut response).unwrap();
        let mut outcome = read_response(&mut response.as_slice(), &plan).unwrap();
        assert_eq!(outcome.status, 1);
        outcome.stdout = substitute(&outcome.stdout, &plan.replacements);
        outcome.stderr = substitute(&outcome.stderr, &plan.replacements);
        assert!(outcome.stderr.contains("999"), "{}", outcome.stderr);
        assert!(
            outcome.stderr.contains(&capture.display().to_string()),
            "{}",
            outcome.stderr
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn response_streams_pulled_files_and_directories() {
        let directory = std::env::temp_dir().join(format!(
            "godray-remote-pull-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("result.bin");
        let folder = directory.join("frames");
        let plan = Plan {
            arguments: Vec::new(),
            uploads: Vec::new(),
            pulls: vec![Pull {
                host: file.clone(),
                remote: "out".to_owned(),
                force: false,
            }],
            directories: vec![DirectoryPull {
                host: folder.clone(),
                remote: "dir".to_owned(),
                force: false,
            }],
            replacements: Vec::new(),
        };
        let mut response = Vec::new();
        write_protocol_header(&mut response).unwrap();
        write_i32(&mut response, 0).unwrap();
        write_bytes(&mut response, b"ok\n").unwrap();
        write_bytes(&mut response, b"").unwrap();
        write_u32(&mut response, 1).unwrap();
        write_u8(&mut response, 1).unwrap();
        write_u64(&mut response, 3).unwrap();
        response.extend_from_slice(b"abc");
        write_u32(&mut response, 1).unwrap();
        write_u8(&mut response, 1).unwrap();
        write_u32(&mut response, 1).unwrap();
        write_string(&mut response, "0.png").unwrap();
        write_u64(&mut response, 2).unwrap();
        response.extend_from_slice(b"hi");
        let outcome = read_response(&mut response.as_slice(), &plan).unwrap();
        assert_eq!(outcome.status, 0);
        assert_eq!(outcome.stdout, "ok\n");
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        assert_eq!(std::fs::read(folder.join("0.png")).unwrap(), b"hi");

        let mut duplicate = Vec::new();
        write_protocol_header(&mut duplicate).unwrap();
        write_i32(&mut duplicate, 0).unwrap();
        write_bytes(&mut duplicate, b"").unwrap();
        write_bytes(&mut duplicate, b"").unwrap();
        write_u32(&mut duplicate, 1).unwrap();
        write_u8(&mut duplicate, 1).unwrap();
        write_u64(&mut duplicate, 1).unwrap();
        duplicate.push(b'x');
        write_u32(&mut duplicate, 0).unwrap();
        let error = read_response(&mut duplicate.as_slice(), &plan).unwrap_err();
        assert!(matches!(error, Error::DestinationExists { .. }));
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        let _ = std::fs::remove_dir_all(&directory);
    }
}
