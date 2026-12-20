use lampas_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DepthUavSupport {
    pub supported: bool,
    pub d32s8_interleaved: bool,
}

impl DepthUavSupport {
    pub fn encode(self, writer: &mut Writer) {
        writer.bool(self.supported);
        writer.bool(self.d32s8_interleaved);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            supported: reader.bool()?,
            d32s8_interleaved: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DebugBreakSupport {
    pub halt_supported: bool,
    pub live_debugging_supported: bool,
    pub cpu_supported: bool,
}

impl DebugBreakSupport {
    pub fn encode(self, writer: &mut Writer) {
        writer.bool(self.halt_supported);
        writer.bool(self.live_debugging_supported);
        writer.bool(self.cpu_supported);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            halt_supported: reader.bool()?,
            live_debugging_supported: reader.bool()?,
            cpu_supported: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ByteOffsetViewsSupport {
    pub supported: bool,
}

impl ByteOffsetViewsSupport {
    pub fn encode(self, writer: &mut Writer) {
        writer.bool(self.supported);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            supported: reader.bool()?,
        })
    }
}
