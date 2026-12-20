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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VariableGroupSharedLimits {
    pub compute: u32,
    pub amplification: u32,
    pub mesh: u32,
}

impl VariableGroupSharedLimits {
    pub const fn legacy() -> Self {
        Self {
            compute: 32_768,
            amplification: 32_768,
            mesh: 28_672,
        }
    }

    pub const fn limit_for_shader_kind(self, shader_kind: u32) -> u32 {
        match shader_kind {
            13 => self.mesh,
            14 => self.amplification,
            _ => self.compute,
        }
    }

    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.compute);
        writer.u32(self.amplification);
        writer.u32(self.mesh);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            compute: reader.u32()?,
            amplification: reader.u32()?,
            mesh: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Raytracing2Support {
    pub clusters_and_ptlas_supported: bool,
    pub template_instance_prefers_compressed1: bool,
}

impl Raytracing2Support {
    pub fn encode(self, writer: &mut Writer) {
        writer.bool(self.clusters_and_ptlas_supported);
        writer.bool(self.template_instance_prefers_compressed1);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            clusters_and_ptlas_supported: reader.bool()?,
            template_instance_prefers_compressed1: reader.bool()?,
        })
    }
}
