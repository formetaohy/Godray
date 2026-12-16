use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lampas_capture::CaptureRequest;
use lampas_format::{CaptureReader, TailCursor, TailStatus, Verification};

use crate::Error;

pub struct RecordArgs {
    pub out: Option<PathBuf>,
    pub frames: String,
    pub timeout: Option<u64>,
    pub exit_after_capture: bool,
    pub max_output_bytes: Option<u64>,
    pub program: Vec<OsString>,
}

pub struct RecordOutcome {
    pub path: PathBuf,
    pub exit_code: Option<i32>,
}

pub fn run(args: RecordArgs) -> Result<RecordOutcome, Error> {
    let program = args.program.split_first().ok_or(Error::MissingProgram)?;
    let executable = PathBuf::from(program.0);
    let layer_library = lampas_capture::resolve_library(&executable_directory()?)?;
    let layer_directory = LayerDirectory::create()?;
    lampas_capture::write_manifest(layer_directory.path(), &layer_library)?;
    let output = args
        .out
        .unwrap_or_else(|| PathBuf::from(format!("capture-{}.lcap", unix_seconds())));
    let output = absolute(&output)?;
    if output.exists() {
        return Err(Error::DestinationExists { path: output });
    }
    let (first_frame, last_frame) = lampas_capture::host::parse_frame_range(&args.frames)
        .ok_or_else(|| lampas_capture::Error::InvalidFrame(args.frames.clone()))?;
    let request = CaptureRequest::new(
        output.clone(),
        first_frame,
        last_frame,
        args.max_output_bytes,
    )?;
    lampas_capture::clear_failure(&output);

    let mut command = Command::new(&executable);
    command.args(program.1);
    command.stdin(Stdio::inherit());
    command.env_remove(lampas_control::CONTROL_DIRECTORY_ENV);
    for (key, value) in request.environment(layer_directory.path()) {
        command.env(key, value);
    }
    let d3d_library = direct3d_library(&executable_directory()?)?;
    lampas_metal::apply_injection_environment(&mut command, &executable_directory()?)?;
    let mut child = spawn_captured(&mut command, d3d_library.as_deref())
        .map_err(|(program, source)| Error::Spawn { program, source })?;
    let deadline = args
        .timeout
        .map(|seconds| Instant::now() + Duration::from_secs(seconds));
    let mut killed = false;
    let mut timed_out = false;
    let mut tail: Option<TailCursor> = None;
    let status = loop {
        if let Some(message) = lampas_capture::read_failure(&output)? {
            let _ = child.kill();
            child.wait()?;
            drop(layer_directory);
            lampas_capture::clear_failure(&output);
            remove_spool_files(&output);
            return Err(Error::CaptureFailed {
                path: output,
                message,
            });
        }
        if args.exit_after_capture {
            if tail.is_none() {
                tail = TailCursor::open(&output).ok();
            }
            if let Some(cursor) = tail.as_mut()
                && cursor.poll()? == TailStatus::Complete
            {
                confirm_capture(&output)?;
                child.kill()?;
                killed = true;
                break child.wait()?;
            }
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if let Some(deadline) = deadline
            && Instant::now() >= deadline
        {
            child.kill()?;
            killed = true;
            timed_out = true;
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    drop(layer_directory);
    let failure = lampas_capture::read_failure(&output)?;
    lampas_capture::clear_failure(&output);
    remove_spool_files(&output);
    if let Some(message) = failure {
        return Err(Error::CaptureFailed {
            path: output,
            message,
        });
    }
    if killed && timed_out {
        eprintln!("w timeout");
    }
    if !output.is_file() {
        return Err(Error::NoCapture {
            path: output,
            exit_code: status.code(),
            frames: if first_frame == last_frame {
                first_frame.to_string()
            } else {
                format!("{first_frame}..{last_frame}")
            },
        });
    }
    Ok(RecordOutcome {
        path: output,
        exit_code: status.code(),
    })
}

fn remove_spool_files(output: &Path) {
    let Some(directory) = output.parent() else {
        return;
    };
    let Some(name) = output.file_name() else {
        return;
    };
    let mut spool_prefix = name.to_owned();
    spool_prefix.push(".spool.");
    let mut capture_prefix = name.to_owned();
    capture_prefix.push(".");
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let bytes = file.as_encoded_bytes();
        let spool = bytes.starts_with(spool_prefix.as_encoded_bytes());
        let partial =
            bytes.starts_with(capture_prefix.as_encoded_bytes()) && bytes.ends_with(b".part");
        if !spool && !partial {
            continue;
        }
        let _ = std::fs::remove_file(entry.path());
    }
}

pub(crate) fn confirm_capture(path: &Path) -> Result<(), Error> {
    let mut reader = CaptureReader::open(path, Verification::Structural)?;
    loop {
        match reader.next_metadata_chunk()? {
            Some(_) => continue,
            None => return Ok(()),
        }
    }
}

struct LayerDirectory(PathBuf);

impl LayerDirectory {
    fn create() -> Result<Self, Error> {
        let path = std::env::temp_dir().join(format!("lampas-layer-{}", std::process::id()));
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for LayerDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn executable_directory() -> Result<PathBuf, Error> {
    let executable = std::env::current_exe()?;
    executable
        .parent()
        .map(Path::to_path_buf)
        .ok_or(Error::MissingExecutableDirectory)
}

pub(crate) fn absolute(path: &Path) -> Result<PathBuf, Error> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    Ok(std::env::current_dir()?.join(path))
}

pub(crate) fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub(crate) fn direct3d_library(executable_dir: &Path) -> Result<Option<PathBuf>, Error> {
    if let Some(configured) = std::env::var_os(lampas_direct3d::LIBRARY_ENV) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Ok(Some(path));
        }
        return Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
            format!(
                "Direct3D capture library override does not exist: {}",
                path.display()
            ),
        )));
    }
    let candidate = executable_dir.join(lampas_direct3d::library_file_name());
    Ok(candidate.is_file().then_some(candidate))
}

#[cfg(windows)]
pub(crate) fn spawn_captured(
    command: &mut Command,
    library: Option<&Path>,
) -> Result<std::process::Child, (String, std::io::Error)> {
    let program = command.get_program().to_string_lossy().into_owned();
    match library {
        Some(library) => lampas_direct3d::windows::spawn_captured(command, library)
            .map_err(|error| (program, std::io::Error::other(error.to_string()))),
        None => command.spawn().map_err(|error| (program, error)),
    }
}

#[cfg(not(windows))]
pub(crate) fn spawn_captured(
    command: &mut Command,
    _library: Option<&Path>,
) -> Result<std::process::Child, (String, std::io::Error)> {
    let program = command.get_program().to_string_lossy().into_owned();
    command.spawn().map_err(|error| (program, error))
}
