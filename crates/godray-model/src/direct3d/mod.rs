pub mod diagnostics;
pub mod geometry;
pub mod swapchain;

pub use diagnostics::{
    D3dAutoBreadcrumb, D3dDebugMessage, D3dDredAllocation, D3dFaultReport, D3dPageFault,
    DumpFileConfig,
};
pub use geometry::{Box3D, Rect, Viewport};
pub use swapchain::{Present, SwapchainDesc};

use godray_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugFile {
    pub path: String,
    pub data: Vec<u8>,
}

impl DebugFile {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.path)?;
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            path: reader.string()?,
            data: reader.bytes()?,
        })
    }
}
