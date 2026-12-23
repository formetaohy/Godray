use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    RenderTarget,
    DepthStencil,
    ShaderResource,
    UnorderedAccess,
}

impl ViewKind {
    pub const fn code(self) -> u8 {
        match self {
            Self::RenderTarget => 0,
            Self::DepthStencil => 1,
            Self::ShaderResource => 2,
            Self::UnorderedAccess => 3,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::RenderTarget),
            1 => Some(Self::DepthStencil),
            2 => Some(Self::ShaderResource),
            3 => Some(Self::UnorderedAccess),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::RenderTarget => "rtv",
            Self::DepthStencil => "dsv",
            Self::ShaderResource => "srv",
            Self::UnorderedAccess => "uav",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewDesc {
    pub format: u32,
    pub dimension: u32,
    pub flags: u32,
    pub first_element: u32,
    pub num_elements: u32,
    pub most_detailed_mip: u32,
    pub mip_levels: u32,
    pub mip_slice: u32,
    pub first_array_slice: u32,
    pub array_size: u32,
    pub first_w_slice: u32,
    pub w_size: u32,
    pub plane_slice: u32,
}

impl ViewDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.u32(self.format);
        writer.u32(self.dimension);
        writer.u32(self.flags);
        writer.u32(self.first_element);
        writer.u32(self.num_elements);
        writer.u32(self.most_detailed_mip);
        writer.u32(self.mip_levels);
        writer.u32(self.mip_slice);
        writer.u32(self.first_array_slice);
        writer.u32(self.array_size);
        writer.u32(self.first_w_slice);
        writer.u32(self.w_size);
        writer.u32(self.plane_slice);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            dimension: reader.u32()?,
            flags: reader.u32()?,
            first_element: reader.u32()?,
            num_elements: reader.u32()?,
            most_detailed_mip: reader.u32()?,
            mip_levels: reader.u32()?,
            mip_slice: reader.u32()?,
            first_array_slice: reader.u32()?,
            array_size: reader.u32()?,
            first_w_slice: reader.u32()?,
            w_size: reader.u32()?,
            plane_slice: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub resource: ObjectId,
    pub kind: ViewKind,
    pub desc: ViewDesc,
}

impl View {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.resource.raw());
        writer.u8(self.kind.code());
        self.desc.encode(writer);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let resource = ObjectId::from_raw(reader.u32()?);
        let code = reader.u8()?;
        let kind = ViewKind::from_code(code).ok_or(Error::UnknownTag {
            kind: "direct3d11 view kind",
            value: u32::from(code),
        })?;
        Ok(Self {
            resource,
            kind,
            desc: ViewDesc::decode(reader)?,
        })
    }
}
