use godray_core::binary::{Reader, Writer};

use crate::codec::{get_option_u32, put_option_u32};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticSeverity {
    Verbose,
    #[default]
    Info,
    Warning,
    Error,
    Corruption,
}

impl DiagnosticSeverity {
    pub const ALL: [Self; 5] = [
        Self::Verbose,
        Self::Info,
        Self::Warning,
        Self::Error,
        Self::Corruption,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Verbose => "verbose",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Corruption => "corruption",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        let text = match lower.as_str() {
            "message" | "debug" => "verbose",
            "warn" => "warning",
            "err" => "error",
            "fatal" | "corrupt" => "corruption",
            other => other,
        };
        Self::ALL
            .into_iter()
            .find(|severity| severity.name() == text)
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::Verbose => 0,
            Self::Info => 1,
            Self::Warning => 2,
            Self::Error => 3,
            Self::Corruption => 4,
        }
    }

    fn from_code(code: u8) -> Result<Self> {
        match code {
            0 => Ok(Self::Verbose),
            1 => Ok(Self::Info),
            2 => Ok(Self::Warning),
            3 => Ok(Self::Error),
            4 => Ok(Self::Corruption),
            value => Err(Error::UnknownTag {
                kind: "diagnostic severity",
                value: u32::from(value),
            }),
        }
    }

    pub const fn from_d3d(value: u32) -> Self {
        match value {
            0 => Self::Corruption,
            1 => Self::Error,
            2 => Self::Warning,
            3 => Self::Info,
            _ => Self::Verbose,
        }
    }
}

pub fn d3d_category_name(category: u32) -> String {
    let name = match category {
        0 => "application-defined",
        1 => "misc",
        2 => "initialization",
        3 => "cleanup",
        4 => "compilation",
        5 => "state-creation",
        6 => "state-setting",
        7 => "state-getting",
        8 => "resource-manipulation",
        9 => "execution",
        10 => "shader",
        11 => "texture",
        12 => "video",
        13 => "video-encode",
        14 => "video-decode",
        15 => "video-process",
        16 => "video-extension",
        _ => return format!("category-{category}"),
    };
    name.to_owned()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticMessage {
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub recording: Option<u32>,
    pub command: Option<u32>,
    pub severity: DiagnosticSeverity,
    pub category: String,
    pub id: String,
    pub message: String,
}

impl DiagnosticMessage {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_u32(writer, self.frame);
        put_option_u32(writer, self.event);
        put_option_u32(writer, self.recording);
        put_option_u32(writer, self.command);
        writer.u8(self.severity.code());
        writer.string(&self.category)?;
        writer.string(&self.id)?;
        writer.string(&self.message)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            frame: get_option_u32(reader)?,
            event: get_option_u32(reader)?,
            recording: get_option_u32(reader)?,
            command: get_option_u32(reader)?,
            severity: DiagnosticSeverity::from_code(reader.u8()?)?,
            category: reader.string()?,
            id: reader.string()?,
            message: reader.string()?,
        })
    }
}
