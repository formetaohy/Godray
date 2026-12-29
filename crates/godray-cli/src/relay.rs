use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use godray_core::CaptureEnvironment;
use godray_core::binary::{Reader, Writer};

use crate::Error;

const MAGIC: &[u8; 8] = b"GODRAYRL";
const PROTOCOL: u32 = 1;
pub(crate) const OP_PROBE: u8 = 0;
pub(crate) const OP_RUN: u8 = 1;
const MAX_STRING_BYTES: usize = 64 << 20;
const MAX_COUNT: usize = 1 << 20;
const COPY_BUFFER_BYTES: usize = 64 << 10;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn protocol(message: impl Into<String>) -> Error {
    Error::Forward(format!("relay protocol: {}", message.into()))
}

pub(crate) fn write_protocol_header(out: &mut impl Write) -> Result<(), Error> {
    out.write_all(MAGIC)?;
    out.write_all(&PROTOCOL.to_le_bytes())?;
    Ok(())
}

pub(crate) fn read_protocol_header(input: &mut impl Read) -> Result<(), Error> {
    let mut magic = [0u8; 8];
    input
        .read_exact(&mut magic)
        .map_err(|error| protocol(format!("cannot read header: {error}")))?;
    if &magic != MAGIC {
        return Err(protocol(
            "remote program did not start the godray relay protocol",
        ));
    }
    let version = read_u32(input)?;
    if version != PROTOCOL {
        return Err(protocol(format!(
            "remote godray uses relay protocol {version}, but this host requires protocol {PROTOCOL}; install matching versions"
        )));
    }
    Ok(())
}

pub(crate) fn write_u8(out: &mut impl Write, value: u8) -> Result<(), Error> {
    out.write_all(&[value])?;
    Ok(())
}

pub(crate) fn write_u32(out: &mut impl Write, value: u32) -> Result<(), Error> {
    out.write_all(&value.to_le_bytes())?;
    Ok(())
}

pub(crate) fn write_i32(out: &mut impl Write, value: i32) -> Result<(), Error> {
    out.write_all(&value.to_le_bytes())?;
    Ok(())
}

pub(crate) fn write_u64(out: &mut impl Write, value: u64) -> Result<(), Error> {
    out.write_all(&value.to_le_bytes())?;
    Ok(())
}

pub(crate) fn write_string(out: &mut impl Write, value: &str) -> Result<(), Error> {
    let length = u32::try_from(value.len())
        .map_err(|_| protocol("string exceeds the 32-bit protocol length"))?;
    write_u32(out, length)?;
    out.write_all(value.as_bytes())?;
    Ok(())
}

pub(crate) fn write_bytes(out: &mut impl Write, value: &[u8]) -> Result<(), Error> {
    write_u64(out, value.len() as u64)?;
    out.write_all(value)?;
    Ok(())
}

pub(crate) fn write_file_bytes(
    out: &mut impl Write,
    file: &mut File,
    length: u64,
    buffer: &mut [u8],
) -> Result<(), Error> {
    write_u64(out, length)?;
    let mut remaining = length;
    while remaining > 0 {
        let count =
            usize::try_from(remaining.min(buffer.len() as u64)).expect("copy chunk fits usize");
        file.read_exact(&mut buffer[..count])?;
        out.write_all(&buffer[..count])?;
        remaining -= count as u64;
    }
    Ok(())
}

pub(crate) fn read_u8(input: &mut impl Read) -> Result<u8, Error> {
    let mut value = [0u8; 1];
    input
        .read_exact(&mut value)
        .map_err(|error| protocol(format!("cannot read byte: {error}")))?;
    Ok(value[0])
}

pub(crate) fn read_bool(input: &mut impl Read) -> Result<bool, Error> {
    match read_u8(input)? {
        0 => Ok(false),
        1 => Ok(true),
        value => Err(protocol(format!("invalid boolean byte {value}"))),
    }
}

pub(crate) fn read_u32(input: &mut impl Read) -> Result<u32, Error> {
    let mut value = [0u8; 4];
    input
        .read_exact(&mut value)
        .map_err(|error| protocol(format!("cannot read u32: {error}")))?;
    Ok(u32::from_le_bytes(value))
}

pub(crate) fn read_i32(input: &mut impl Read) -> Result<i32, Error> {
    let mut value = [0u8; 4];
    input
        .read_exact(&mut value)
        .map_err(|error| protocol(format!("cannot read i32: {error}")))?;
    Ok(i32::from_le_bytes(value))
}

pub(crate) fn read_u64(input: &mut impl Read) -> Result<u64, Error> {
    let mut value = [0u8; 8];
    input
        .read_exact(&mut value)
        .map_err(|error| protocol(format!("cannot read u64: {error}")))?;
    Ok(u64::from_le_bytes(value))
}

pub(crate) fn read_count(input: &mut impl Read) -> Result<usize, Error> {
    let count = read_u32(input)? as usize;
    if count > MAX_COUNT {
        return Err(protocol(format!(
            "count {count} exceeds the protocol limit"
        )));
    }
    Ok(count)
}

pub(crate) fn read_bytes(input: &mut impl Read) -> Result<Vec<u8>, Error> {
    let length = read_u64(input)?;
    let length = usize::try_from(length).map_err(|_| protocol("byte length overflows usize"))?;
    if length > MAX_STRING_BYTES {
        return Err(protocol(format!(
            "byte payload {length} exceeds the protocol limit"
        )));
    }
    let mut bytes = vec![0u8; length];
    input
        .read_exact(&mut bytes)
        .map_err(|error| protocol(format!("cannot read payload: {error}")))?;
    Ok(bytes)
}

pub(crate) fn read_string(input: &mut impl Read) -> Result<String, Error> {
    let length = read_u32(input)? as usize;
    if length > MAX_STRING_BYTES {
        return Err(protocol(format!(
            "string {length} exceeds the protocol limit"
        )));
    }
    let mut bytes = vec![0u8; length];
    input
        .read_exact(&mut bytes)
        .map_err(|error| protocol(format!("cannot read string: {error}")))?;
    String::from_utf8(bytes).map_err(|error| protocol(format!("invalid utf-8 string: {error}")))
}

pub(crate) fn copy_exact(
    input: &mut impl Read,
    output: &mut impl Write,
    mut remaining: u64,
    buffer: &mut [u8],
) -> Result<(), Error> {
    while remaining > 0 {
        let count =
            usize::try_from(remaining.min(buffer.len() as u64)).expect("copy chunk fits usize");
        input
            .read_exact(&mut buffer[..count])
            .map_err(|error| protocol(format!("cannot read payload: {error}")))?;
        output.write_all(&buffer[..count])?;
        remaining -= count as u64;
    }
    Ok(())
}

fn validate_marker(marker: &str) -> Result<(), Error> {
    if marker.is_empty()
        || marker.contains('\0')
        || marker.contains('/')
        || marker.contains('\\')
        || !matches!(
            Path::new(marker)
                .components()
                .collect::<Vec<_>>()
                .as_slice(),
            [Component::Normal(_)]
        )
    {
        return Err(protocol(format!(
            "file marker {marker:?} is not a single relative name"
        )));
    }
    Ok(())
}

struct TempDirectory {
    path: PathBuf,
    previous: PathBuf,
}

impl TempDirectory {
    fn create() -> Result<Self, Error> {
        let unique = format!(
            "godray-relay-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir(&path)?;
        let previous = std::env::current_dir()?;
        std::env::set_current_dir(&path)?;
        Ok(Self { path, previous })
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.previous);
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn execute_command(arguments: Vec<String>) -> (i32, Vec<u8>, Vec<u8>) {
    use clap::Parser;
    let mut argv = Vec::with_capacity(arguments.len() + 1);
    argv.push("godray".to_owned());
    argv.extend(arguments);
    let arguments = match crate::Arguments::try_parse_from(argv) {
        Ok(arguments) => arguments,
        Err(error) => {
            return (1, Vec::new(), format!("error {error}\n").into_bytes());
        }
    };
    if matches!(
        arguments.command,
        crate::Command::Session { .. } | crate::Command::Relay
    ) {
        return (
            1,
            Vec::new(),
            "error relay cannot execute an interactive or relay command\n"
                .as_bytes()
                .to_vec(),
        );
    }
    let mut session = crate::session::Session::default();
    let (result, notes) =
        crate::capture_notes(|| crate::dispatch::execute(arguments.command, &mut session));
    match result {
        Ok(output) => (0, output.into_bytes(), notes.into_bytes()),
        Err(error) => {
            let (error, output) = error.split_output();
            (
                error.exit_code(),
                output.into_bytes(),
                format!("{notes}error {error}\n").into_bytes(),
            )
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
    let temp = TempDirectory::create()?;
    let mut copy_buffer = vec![0u8; COPY_BUFFER_BYTES];
    for upload in &request.uploads {
        let destination = temp.path.join(&upload.marker);
        let mut file = File::create(&destination)?;
        copy_exact(input, &mut file, upload.length, &mut copy_buffer)?;
        file.flush()?;
    }
    let (status, stdout, stderr) = execute_command(request.arguments.clone());
    write_protocol_header(out)?;
    write_i32(out, status)?;
    write_bytes(out, &stdout)?;
    write_bytes(out, &stderr)?;
    let mut buffer = vec![0u8; COPY_BUFFER_BYTES];
    write_u32(out, request.outputs.len() as u32)?;
    for marker in &request.outputs {
        write_response_file(out, &temp.path.join(marker), &mut buffer)?;
    }
    write_u32(out, request.directories.len() as u32)?;
    for marker in &request.directories {
        write_response_directory(out, &temp.path.join(marker), &mut buffer)?;
    }
    out.flush()?;
    Ok(())
}

struct Upload {
    marker: String,
    length: u64,
}

struct Request {
    arguments: Vec<String>,
    uploads: Vec<Upload>,
    outputs: Vec<String>,
    directories: Vec<String>,
}

fn read_request(input: &mut impl Read) -> Result<Request, Error> {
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
    Ok(Request {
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

pub(crate) fn decode_environment(bytes: &[u8]) -> Result<CaptureEnvironment, Error> {
    let mut reader = Reader::new(bytes);
    let environment = CaptureEnvironment::decode(&mut reader)
        .map_err(|error| protocol(format!("invalid remote environment: {error}")))?;
    reader
        .finish()
        .map_err(|error| protocol(format!("invalid remote environment: {error}")))?;
    Ok(environment)
}
