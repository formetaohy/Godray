use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceAccess {
    Read,
    Write,
    ReadWrite,
}

impl ResourceAccess {
    pub fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }

    pub fn reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub fn combine(self, other: Self) -> Self {
        match (
            self.reads() || other.reads(),
            self.writes() || other.writes(),
        ) {
            (true, true) => Self::ReadWrite,
            (true, false) => Self::Read,
            (false, true) => Self::Write,
            (false, false) => Self::Read,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContentCaptureStats {
    pub captured: u32,
    pub captured_bytes: u64,
    pub skipped: u32,
    pub skipped_bytes: u64,
    pub reused: u32,
    pub reused_bytes: u64,
}

impl ContentCaptureStats {
    pub fn is_consistent(self) -> bool {
        self.reused <= self.captured && self.reused_bytes <= self.captured_bytes
    }

    pub fn summary(&self) -> String {
        format!(
            "captured={} capturedBytes={} skipped={} skippedBytes={} reused={} reusedBytes={}",
            self.captured,
            self.captured_bytes,
            self.skipped,
            self.skipped_bytes,
            self.reused,
            self.reused_bytes
        )
    }

    pub fn merge(&mut self, other: &Self) {
        self.captured = self.captured.saturating_add(other.captured);
        self.captured_bytes = self.captured_bytes.saturating_add(other.captured_bytes);
        self.skipped = self.skipped.saturating_add(other.skipped);
        self.skipped_bytes = self.skipped_bytes.saturating_add(other.skipped_bytes);
        self.reused = self.reused.saturating_add(other.reused);
        self.reused_bytes = self.reused_bytes.saturating_add(other.reused_bytes);
    }

    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.captured);
        writer.u64(self.captured_bytes);
        writer.u32(self.skipped);
        writer.u64(self.skipped_bytes);
        writer.u32(self.reused);
        writer.u64(self.reused_bytes);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            captured: reader.u32()?,
            captured_bytes: reader.u64()?,
            skipped: reader.u32()?,
            skipped_bytes: reader.u64()?,
            reused: reader.u32()?,
            reused_bytes: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentReuse {
    pub frame: u32,
    pub stage: ContentStage,
    pub resource: ObjectId,
    pub source: ContentStage,
}

impl ContentReuse {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.frame);
        self.stage.encode(writer);
        writer.u32(self.resource.raw());
        self.source.encode(writer);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            frame: reader.u32()?,
            stage: ContentStage::decode(reader)?,
            resource: ObjectId::from_raw(reader.u32()?),
            source: ContentStage::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContentStage {
    Start,
    End,
}

impl ContentStage {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::Start => 0,
            Self::End => 1,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Start),
            1 => Some(Self::End),
            _ => None,
        }
    }

    pub fn encode(self, writer: &mut Writer) {
        writer.u8(self.code());
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let code = reader.u8()?;
        Self::from_code(code).ok_or(Error::UnknownTag {
            kind: "content stage",
            value: u32::from(code),
        })
    }
}

impl std::fmt::Display for ContentStage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}
