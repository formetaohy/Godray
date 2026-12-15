use lampas_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DumpFileConfig {
    pub options: Option<u32>,
    pub retain: Option<bool>,
}

impl DumpFileConfig {
    pub(crate) fn encode(self, writer: &mut Writer) {
        match self.options {
            Some(options) => {
                writer.bool(true);
                writer.u32(options);
            }
            None => writer.bool(false),
        }
        match self.retain {
            Some(retain) => {
                writer.bool(true);
                writer.bool(retain);
            }
            None => writer.bool(false),
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let options = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let retain = if reader.bool()? {
            Some(reader.bool()?)
        } else {
            None
        };
        Ok(Self { options, retain })
    }

    pub fn with_options(self, options: u32) -> Self {
        Self {
            options: Some(options),
            ..self
        }
    }

    pub fn with_retain(self, retain: bool) -> Self {
        Self {
            retain: Some(retain),
            ..self
        }
    }
}
