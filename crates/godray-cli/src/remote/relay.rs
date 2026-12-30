use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use godray_core::CaptureEnvironment;
use godray_core::binary::Writer;

use crate::Error;

use super::protocol::{
    OP_PROBE, OP_RUN, copy_exact, read_bool, read_count, read_protocol_header, read_string,
    read_u8, read_u64, validate_marker, write_bytes, write_file_bytes, write_i32,
    write_protocol_header, write_string, write_u8, write_u32,
};

const COPY_BUFFER_BYTES: usize = 64 << 10;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
static WORKSPACE_LOCK: Mutex<()> = Mutex::new(());

fn protocol(message: impl Into<String>) -> Error {
    Error::Forward(format!("relay protocol: {}", message.into()))
}

struct Workspace {
    path: PathBuf,
    previous: PathBuf,
    root: PathBuf,
}

impl Workspace {
    fn create() -> Result<Self, Error> {
        let unique = format!(
            "godray-relay-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir(&path)?;
        let previous = std::env::current_dir()?;
        if let Err(error) = std::env::set_current_dir(&path) {
            let _ = fs::remove_dir_all(&path);
            return Err(error.into());
        }
        let root = std::env::current_dir()?;
        Ok(Self {
            path,
            previous,
            root,
        })
    }

    fn join(&self, marker: &str) -> PathBuf {
        self.root.join(marker)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.previous);
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn strip_workspace(text: String, root: &Path) -> String {
    let root = root.to_string_lossy();
    let separated = format!("{root}{}", std::path::MAIN_SEPARATOR);
    text.replace(&separated, "").replace(root.as_ref(), ".")
}

fn execute_command(arguments: Vec<String>) -> (i32, String, String) {
    use clap::Parser;
    let mut argv = Vec::with_capacity(arguments.len() + 1);
    argv.push("godray".to_owned());
    argv.extend(arguments);
    let arguments = match crate::Arguments::try_parse_from(argv) {
        Ok(arguments) => arguments,
        Err(error) => {
            return (1, String::new(), format!("error {error}\n"));
        }
    };
    if matches!(
        arguments.command,
        crate::Command::Session { .. } | crate::Command::Relay
    ) {
        return (
            1,
            String::new(),
            "error relay cannot execute an interactive or relay command\n".to_owned(),
        );
    }
    let mut session = crate::session::Session::default();
    let (result, notes) =
        crate::capture_notes(|| crate::dispatch::execute(arguments.command, &mut session));
    match result {
        Ok(output) => (0, output, notes),
        Err(error) => {
            let (error, output) = error.split_output();
            (error.exit_code(), output, format!("{notes}error {error}\n"))
        }
    }
}

fn probe_response(out: &mut impl Write) -> Result<(), Error> {
    write_protocol_header(out)?;
    write_string(out, godray_core::VERSION)?;
    let mut encoded = Writer::new();
    CaptureEnvironment::current()
        .encode(&mut encoded)
        .map_err(|error| protocol(format!("cannot encode environment: {error}")))?;
    write_bytes(out, encoded.as_slice())?;
    out.flush()?;
    Ok(())
}

fn write_response_file(out: &mut impl Write, path: &Path, buffer: &mut [u8]) -> Result<(), Error> {
    if !path.is_file() {
        write_u8(out, 0)?;
        return Ok(());
    }
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    write_u8(out, 1)?;
    write_file_bytes(out, &mut file, length, buffer)
}

fn write_response_directory(
    out: &mut impl Write,
    path: &Path,
    buffer: &mut [u8],
) -> Result<(), Error> {
    if !path.is_dir() {
        write_u8(out, 0)?;
        return Ok(());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if !file_type.is_file() {
            return Err(protocol(format!(
                "remote output directory {} contains a non-file entry",
                path.display()
            )));
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| protocol("remote output directory contains a non-UTF-8 name"))?;
        validate_marker(&name)?;
        entries.push((name, entry.path()));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    write_u8(out, 1)?;
    write_u32(
        out,
        u32::try_from(entries.len())
            .map_err(|_| protocol("remote output directory holds too many files"))?,
    )?;
    for (name, path) in entries {
        write_string(out, &name)?;
        let mut file = File::open(&path)?;
        let length = file.metadata()?.len();
        write_file_bytes(out, &mut file, length, buffer)?;
    }
    Ok(())
}

fn run_response<R: Read>(
    out: &mut impl Write,
    input: &mut R,
    request: &Request,
) -> Result<(), Error> {
    let _guard = request.workspace.then(|| {
        WORKSPACE_LOCK
            .lock()
            .expect("workspace lock must not poison")
    });
    let workspace = if request.workspace {
        Some(Workspace::create()?)
    } else {
        None
    };
    let mut copy_buffer = vec![0u8; COPY_BUFFER_BYTES];
    for upload in &request.uploads {
        let destination = workspace
            .as_ref()
            .expect("transfer request must own a workspace")
            .join(&upload.marker);
        let mut file = File::create(&destination)?;
        copy_exact(input, &mut file, upload.length, &mut copy_buffer)?;
        file.flush()?;
    }
    let (status, mut stdout, mut stderr) = execute_command(request.arguments.clone());
    if let Some(workspace) = &workspace {
        stdout = strip_workspace(stdout, &workspace.root);
        stderr = strip_workspace(stderr, &workspace.root);
    }
    write_protocol_header(out)?;
    write_i32(out, status)?;
    write_bytes(out, stdout.as_bytes())?;
    write_bytes(out, stderr.as_bytes())?;
    let mut buffer = vec![0u8; COPY_BUFFER_BYTES];
    write_u32(
        out,
        u32::try_from(request.outputs.len())
            .map_err(|_| protocol("remote outputs exceed the protocol limit"))?,
    )?;
    for marker in &request.outputs {
        let path = workspace
            .as_ref()
            .expect("transfer request must own a workspace")
            .join(marker);
        write_response_file(out, &path, &mut buffer)?;
    }
    write_u32(
        out,
        u32::try_from(request.directories.len())
            .map_err(|_| protocol("remote output directories exceed the protocol limit"))?,
    )?;
    for marker in &request.directories {
        let path = workspace
            .as_ref()
            .expect("transfer request must own a workspace")
            .join(marker);
        write_response_directory(out, &path, &mut buffer)?;
    }
    out.flush()?;
    Ok(())
}

struct Upload {
    marker: String,
    length: u64,
}

struct Request {
    workspace: bool,
    arguments: Vec<String>,
    uploads: Vec<Upload>,
    outputs: Vec<String>,
    directories: Vec<String>,
}

fn read_request(input: &mut impl Read) -> Result<Request, Error> {
    let workspace = read_bool(input)?;
    let arguments_count = read_count(input)?;
    let mut arguments = Vec::with_capacity(arguments_count);
    for _ in 0..arguments_count {
        arguments.push(read_string(input)?);
    }
    let uploads_count = read_count(input)?;
    let mut uploads = Vec::with_capacity(uploads_count);
    for _ in 0..uploads_count {
        let marker = read_string(input)?;
        validate_marker(&marker)?;
        let length = read_u64(input)?;
        uploads.push(Upload { marker, length });
    }
    let outputs_count = read_count(input)?;
    let mut outputs = Vec::with_capacity(outputs_count);
    for _ in 0..outputs_count {
        let marker = read_string(input)?;
        validate_marker(&marker)?;
        outputs.push(marker);
    }
    let directories_count = read_count(input)?;
    let mut directories = Vec::with_capacity(directories_count);
    for _ in 0..directories_count {
        let marker = read_string(input)?;
        validate_marker(&marker)?;
        directories.push(marker);
    }
    if !workspace && (!uploads.is_empty() || !outputs.is_empty() || !directories.is_empty()) {
        return Err(protocol("file transfer requires a relay workspace"));
    }
    Ok(Request {
        workspace,
        arguments,
        uploads,
        outputs,
        directories,
    })
}

pub(crate) fn serve_io<R: Read, W: Write>(input: &mut R, output: &mut W) -> Result<(), Error> {
    read_protocol_header(input)?;
    let opcode = read_u8(input)?;
    match opcode {
        OP_PROBE => probe_response(output),
        OP_RUN => {
            let request = read_request(input)?;
            run_response(output, input, &request)
        }
        other => Err(protocol(format!("unknown operation {other}"))),
    }
}

pub(crate) fn serve() -> Result<(), Error> {
    godray_metal::prepare_validation()?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = BufReader::new(stdin.lock());
    let mut output = BufWriter::new(stdout.lock());
    serve_io(&mut input, &mut output)
}
