use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path};

use godray_core::CaptureEnvironment;
use godray_core::binary::Reader;

use crate::Error;

const MAGIC: &[u8; 8] = b"GODRAYRL";
const PROTOCOL: u32 = 2;
pub(crate) const OP_PROBE: u8 = 0;
pub(crate) const OP_RUN: u8 = 1;
const MAX_STRING_BYTES: usize = 64 << 20;
const MAX_COUNT: usize = 1 << 20;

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

pub(crate) fn write_bool(out: &mut impl Write, value: bool) -> Result<(), Error> {
    write_u8(out, u8::from(value))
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

pub(crate) fn validate_marker(marker: &str) -> Result<(), Error> {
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

pub(crate) fn decode_environment(bytes: &[u8]) -> Result<CaptureEnvironment, Error> {
    let mut reader = Reader::new(bytes);
    let environment = CaptureEnvironment::decode(&mut reader)
        .map_err(|error| protocol(format!("invalid remote environment: {error}")))?;
    reader
        .finish()
        .map_err(|error| protocol(format!("invalid remote environment: {error}")))?;
    Ok(environment)
}
