use std::path::PathBuf;

use thiserror::Error;

use crate::path;

pub const REQUEST_FILE: &str = "request.bin";
pub const STATUS_FILE: &str = "status.bin";
pub const METADATA_FILE: &str = "target.bin";

#[derive(Debug, Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Format(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    pub id: u64,
    pub path: PathBuf,
    pub skip: u32,
    pub frames: u32,
    pub max_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetState {
    Armed,
    Capturing,
    Captured,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetRecord {
    pub name: String,
    pub pid: u32,
    pub log: PathBuf,
}

struct Encoder {
    bytes: Vec<u8>,
}

impl Encoder {
    fn new(magic: &[u8]) -> Self {
        Self {
            bytes: magic.to_vec(),
        }
    }

    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn bytes(&mut self, value: &[u8]) {
        self.u32(u32::try_from(value.len()).expect("control payload length fits u32"));
        self.bytes.extend_from_slice(value);
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

struct Decoder<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Decoder<'a> {
    fn new(bytes: &'a [u8], magic: &[u8]) -> Result<Self, Error> {
        if !bytes.starts_with(magic) {
            return Err(Error::Format(
                "unexpected control payload header".to_owned(),
            ));
        }
        Ok(Self {
            bytes,
            offset: magic.len(),
        })
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or_else(|| Error::Format("control payload offset overflow".to_owned()))?;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or_else(|| Error::Format("control payload is truncated".to_owned()))?;
        self.offset = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, Error> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn bytes(&mut self) -> Result<&'a [u8], Error> {
        let length = self.u32()? as usize;
        self.take(length)
    }

    fn finish(self) -> Result<(), Error> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err(Error::Format(
                "control payload has trailing bytes".to_owned(),
            ))
        }
    }
}

const TRIGGER_MAGIC: &[u8] = b"LCT1";
const RESULT_MAGIC: &[u8] = b"LCR1";
const STATUS_MAGIC: &[u8] = b"LCS1";
const TARGET_MAGIC: &[u8] = b"LCG1";

impl Trigger {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new(TRIGGER_MAGIC);
        out.u64(self.id);
        out.u32(self.frames);
        out.u32(self.skip);
        match self.max_bytes {
            Some(limit) => {
                out.u8(1);
                out.u64(limit);
            }
            None => {
                out.u8(0);
                out.u64(0);
            }
        }
        out.bytes(&path::encode(&self.path));
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let mut input = Decoder::new(bytes, TRIGGER_MAGIC)?;
        let id = input.u64()?;
        let frames = input.u32()?;
        let skip = input.u32()?;
        let has_limit = input.u8()?;
        let limit = input.u64()?;
        let path = path::decode(input.bytes()?).map_err(Error::Format)?;
        input.finish()?;
        let max_bytes = match has_limit {
            0 => None,
            1 => Some(limit),
            other => {
                return Err(Error::Format(format!(
                    "invalid trigger size-limit flag {other}"
                )));
            }
        };
        if frames == 0 {
            return Err(Error::Format(
                "capture frame count must be positive".to_owned(),
            ));
        }
        if max_bytes == Some(0) {
            return Err(Error::Format(
                "capture size limit must be positive".to_owned(),
            ));
        }
        Ok(Self {
            id,
            path,
            skip,
            frames,
            max_bytes,
        })
    }
}

pub fn encode_result(outcome: &Result<PathBuf, String>) -> Vec<u8> {
    let mut out = Encoder::new(RESULT_MAGIC);
    match outcome {
        Ok(path) => {
            out.u8(0);
            out.bytes(&path::encode(path));
        }
        Err(message) => {
            out.u8(1);
            out.bytes(message.as_bytes());
        }
    }
    out.finish()
}

pub fn decode_result(bytes: &[u8]) -> Result<Result<PathBuf, String>, Error> {
    let mut input = Decoder::new(bytes, RESULT_MAGIC)?;
    let status = input.u8()?;
    let payload = input.bytes()?;
    input.finish()?;
    match status {
        0 => Ok(Ok(path::decode(payload).map_err(Error::Format)?)),
        1 => Ok(Err(String::from_utf8(payload.to_vec())
            .map_err(|error| Error::Format(error.to_string()))?)),
        other => Err(Error::Format(format!(
            "invalid control result status {other}"
        ))),
    }
}

impl TargetState {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new(STATUS_MAGIC);
        match self {
            Self::Armed => out.u8(0),
            Self::Capturing => out.u8(1),
            Self::Captured => out.u8(2),
            Self::Failed(message) => {
                out.u8(3);
                out.bytes(message.as_bytes());
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let mut input = Decoder::new(bytes, STATUS_MAGIC)?;
        let status = input.u8()?;
        let state = match status {
            0 => Self::Armed,
            1 => Self::Capturing,
            2 => Self::Captured,
            3 => Self::Failed(
                String::from_utf8(input.bytes()?.to_vec())
                    .map_err(|error| Error::Format(error.to_string()))?,
            ),
            other => {
                return Err(Error::Format(format!(
                    "invalid target state status {other}"
                )));
            }
        };
        input.finish()?;
        Ok(state)
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Armed => "armed",
            Self::Capturing => "capturing",
            Self::Captured => "captured",
            Self::Failed(_) => "failed",
        }
    }
}

impl TargetRecord {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new(TARGET_MAGIC);
        out.bytes(self.name.as_bytes());
        out.u32(self.pid);
        out.bytes(&path::encode(&self.log));
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let mut input = Decoder::new(bytes, TARGET_MAGIC)?;
        let name = String::from_utf8(input.bytes()?.to_vec())
            .map_err(|error| Error::Format(error.to_string()))?;
        let pid = input.u32()?;
        let log = path::decode(input.bytes()?).map_err(Error::Format)?;
        input.finish()?;
        Ok(Self { name, pid, log })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_round_trips_with_and_without_limit() {
        let trigger = Trigger {
            id: 42,
            path: PathBuf::from("captures/frame one.lcap"),
            skip: 4,
            frames: 3,
            max_bytes: Some(4096),
        };
        assert_eq!(Trigger::decode(&trigger.encode()).unwrap(), trigger);
        let unlimited = Trigger {
            max_bytes: None,
            ..trigger
        };
        assert_eq!(Trigger::decode(&unlimited.encode()).unwrap(), unlimited);
    }

    #[test]
    fn result_state_and_record_round_trip() {
        let ok = Ok(PathBuf::from("frame.lcap"));
        assert_eq!(decode_result(&encode_result(&ok)).unwrap(), ok);
        let err: Result<PathBuf, String> = Err("no frame".to_owned());
        assert_eq!(decode_result(&encode_result(&err)).unwrap(), err);
        let failed = TargetState::Failed("bad state".to_owned());
        assert_eq!(TargetState::decode(&failed.encode()).unwrap(), failed);
        let record = TargetRecord {
            name: "app".to_owned(),
            pid: 77,
            log: PathBuf::from("out.log"),
        };
        assert_eq!(TargetRecord::decode(&record.encode()).unwrap(), record);
    }

    #[test]
    fn rejects_zero_frames_and_trailing_bytes() {
        let trigger = Trigger {
            id: 1,
            path: PathBuf::from("x"),
            skip: 0,
            frames: 0,
            max_bytes: None,
        };
        assert!(Trigger::decode(&trigger.encode()).is_err());
        let mut encoded = encode_result(&Ok::<PathBuf, String>(PathBuf::from("x")));
        encoded.push(0);
        assert!(decode_result(&encoded).is_err());
    }
}
