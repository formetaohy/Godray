use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use super::BufferAddress;
use super::descriptor::{Descriptor, DescriptorRef};
use super::meta_command::MetaCommandPayload;
use super::queue::Marker;
use super::raytracing::{
    AccelerationStructureBuild, AccelerationStructureCopy, AccelerationStructureEmit,
    DispatchRaysDesc, RtAsOperationDesc,
};
use super::resource::ResourceClear;
use super::workgraph::{DispatchGraphInput, SetProgram};
use super::{
    get_f32x4, get_option_object, get_u32_slice, put_f32x4, put_option_object, put_u32_slice,
};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubresourceFootprint {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub row_pitch: u32,
}

impl SubresourceFootprint {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.format);
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.depth);
        writer.u32(self.row_pitch);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            width: reader.u32()?,
            height: reader.u32()?,
            depth: reader.u32()?,
            row_pitch: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureCopyLocation {
    Resource {
        resource: ObjectId,
        subresource: u32,
    },
    PlacedFootprint {
        resource: ObjectId,
        offset: u64,
        footprint: SubresourceFootprint,
    },
}

impl TextureCopyLocation {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Resource {
                resource,
                subresource,
            } => {
                writer.u8(0);
                writer.u32(resource.raw());
                writer.u32(*subresource);
            }
            Self::PlacedFootprint {
                resource,
                offset,
                footprint,
            } => {
                writer.u8(1);
                writer.u32(resource.raw());
                writer.u64(*offset);
                footprint.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Resource {
                resource: ObjectId::from_raw(reader.u32()?),
                subresource: reader.u32()?,
            }),
            1 => Ok(Self::PlacedFootprint {
                resource: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                footprint: SubresourceFootprint::decode(reader)?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d texture copy location",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Box3D {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

impl Box3D {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.u32(self.left);
        writer.u32(self.top);
        writer.u32(self.front);
        writer.u32(self.right);
        writer.u32(self.bottom);
        writer.u32(self.back);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            left: reader.u32()?,
            top: reader.u32()?,
            front: reader.u32()?,
            right: reader.u32()?,
            bottom: reader.u32()?,
            back: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceBarrier {
    Transition {
        resource: ObjectId,
        subresource: u32,
        before: u32,
        after: u32,
        flags: u32,
    },
    Uav {
        resource: Option<ObjectId>,
    },
    Aliasing {
        before: Option<ObjectId>,
        after: Option<ObjectId>,
    },
}

impl ResourceBarrier {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Transition {
                resource,
                subresource,
                before,
                after,
                flags,
            } => {
                writer.u8(0);
                writer.u32(resource.raw());
                writer.u32(subresource);
                writer.u32(before);
                writer.u32(after);
                writer.u32(flags);
            }
            Self::Uav { resource } => {
                writer.u8(1);
                put_option_object(writer, resource);
            }
            Self::Aliasing { before, after } => {
                writer.u8(2);
                put_option_object(writer, before);
                put_option_object(writer, after);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Transition {
                resource: ObjectId::from_raw(reader.u32()?),
                subresource: reader.u32()?,
                before: reader.u32()?,
                after: reader.u32()?,
                flags: reader.u32()?,
            }),
            1 => Ok(Self::Uav {
                resource: get_option_object(reader)?,
            }),
            2 => Ok(Self::Aliasing {
                before: get_option_object(reader)?,
                after: get_option_object(reader)?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d resource barrier",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarrierSubresourceRange {
    pub index_or_first_mip: u32,
    pub num_mip_levels: u32,
    pub first_array_slice: u32,
    pub num_array_slices: u32,
    pub first_plane: u32,
    pub num_planes: u32,
}

impl BarrierSubresourceRange {
    pub fn texture_indices(self, desc: &super::ResourceDesc) -> Vec<usize> {
        let count = desc.subresource_count() as usize;
        let super::ResourceKind::Texture(texture) = &desc.kind else {
            return Vec::new();
        };
        if self.num_mip_levels == 0 {
            if self.index_or_first_mip == u32::MAX {
                return (0..count).collect();
            }
            let index = self.index_or_first_mip as usize;
            return (index < count).then_some(index).into_iter().collect();
        }
        let mips = u32::from(texture.mip_levels.max(1));
        let arrays = match texture.dimension {
            super::TextureDimension::Texture3D => 1,
            _ => u32::from(texture.depth_or_array_size.max(1)),
        };
        let planes = desc.plane_count();
        let first_mip = self.index_or_first_mip.min(mips);
        let mip_end = first_mip.saturating_add(self.num_mip_levels).min(mips);
        let first_array = self.first_array_slice.min(arrays);
        let array_end = first_array
            .saturating_add(self.num_array_slices)
            .min(arrays);
        let first_plane = self.first_plane.min(planes);
        let plane_end = first_plane.saturating_add(self.num_planes).min(planes);
        let mut indices = Vec::new();
        for plane in first_plane..plane_end {
            for array in first_array..array_end {
                for mip in first_mip..mip_end {
                    let index = (mip + array * mips + plane * mips * arrays) as usize;
                    if index < count {
                        indices.push(index);
                    }
                }
            }
        }
        indices
    }

    fn encode(self, writer: &mut Writer) {
        writer.u32(self.index_or_first_mip);
        writer.u32(self.num_mip_levels);
        writer.u32(self.first_array_slice);
        writer.u32(self.num_array_slices);
        writer.u32(self.first_plane);
        writer.u32(self.num_planes);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            index_or_first_mip: reader.u32()?,
            num_mip_levels: reader.u32()?,
            first_array_slice: reader.u32()?,
            num_array_slices: reader.u32()?,
            first_plane: reader.u32()?,
            num_planes: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyDescriptorsRange {
    pub num_descriptors: u32,
    pub destination: DescriptorRef,
    pub source: DescriptorRef,
}

impl CopyDescriptorsRange {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.num_descriptors);
        put_descriptor_ref(writer, self.destination);
        put_descriptor_ref(writer, self.source);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            num_descriptors: reader.u32()?,
            destination: get_descriptor_ref(reader)?,
            source: get_descriptor_ref(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnhancedBarrier {
    Global {
        sync_before: u32,
        sync_after: u32,
        access_before: u32,
        access_after: u32,
    },
    Texture {
        resource: ObjectId,
        range: BarrierSubresourceRange,
        sync_before: u32,
        sync_after: u32,
        access_before: u32,
        access_after: u32,
        layout_before: u32,
        layout_after: u32,
        flags: u32,
    },
    Buffer {
        resource: ObjectId,
        offset: u64,
        size: u64,
        sync_before: u32,
        sync_after: u32,
        access_before: u32,
        access_after: u32,
    },
    DescriptorHeap {
        descriptor: DescriptorRef,
        num_descriptors: u32,
        sync_before: u32,
        sync_after: u32,
        access_before: u32,
        access_after: u32,
    },
}

impl EnhancedBarrier {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Global {
                sync_before,
                sync_after,
                access_before,
                access_after,
            } => {
                writer.u8(0);
                writer.u32(*sync_before);
                writer.u32(*sync_after);
                writer.u32(*access_before);
                writer.u32(*access_after);
            }
            Self::Texture {
                resource,
                range,
                sync_before,
                sync_after,
                access_before,
                access_after,
                layout_before,
                layout_after,
                flags,
            } => {
                writer.u8(1);
                writer.u32(resource.raw());
                range.encode(writer);
                writer.u32(*sync_before);
                writer.u32(*sync_after);
                writer.u32(*access_before);
                writer.u32(*access_after);
                writer.u32(*layout_before);
                writer.u32(*layout_after);
                writer.u32(*flags);
            }
            Self::Buffer {
                resource,
                offset,
                size,
                sync_before,
                sync_after,
                access_before,
                access_after,
            } => {
                writer.u8(2);
                writer.u32(resource.raw());
                writer.u64(*offset);
                writer.u64(*size);
                writer.u32(*sync_before);
                writer.u32(*sync_after);
                writer.u32(*access_before);
                writer.u32(*access_after);
            }
            Self::DescriptorHeap {
                descriptor,
                num_descriptors,
                sync_before,
                sync_after,
                access_before,
                access_after,
            } => {
                writer.u8(3);
                put_descriptor_ref(writer, *descriptor);
                writer.u32(*num_descriptors);
                writer.u32(*sync_before);
                writer.u32(*sync_after);
                writer.u32(*access_before);
                writer.u32(*access_after);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Global {
                sync_before: reader.u32()?,
                sync_after: reader.u32()?,
                access_before: reader.u32()?,
                access_after: reader.u32()?,
            }),
            1 => Ok(Self::Texture {
                resource: ObjectId::from_raw(reader.u32()?),
                range: BarrierSubresourceRange::decode(reader)?,
                sync_before: reader.u32()?,
                sync_after: reader.u32()?,
                access_before: reader.u32()?,
                access_after: reader.u32()?,
                layout_before: reader.u32()?,
                layout_after: reader.u32()?,
                flags: reader.u32()?,
            }),
            2 => Ok(Self::Buffer {
                resource: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                size: reader.u64()?,
                sync_before: reader.u32()?,
                sync_after: reader.u32()?,
                access_before: reader.u32()?,
                access_after: reader.u32()?,
            }),
            3 => Ok(Self::DescriptorHeap {
                descriptor: get_descriptor_ref(reader)?,
                num_descriptors: reader.u32()?,
                sync_before: reader.u32()?,
                sync_after: reader.u32()?,
                access_before: reader.u32()?,
                access_after: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d enhanced barrier",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplePosition {
    pub x: i8,
    pub y: i8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferImmediateWrite {
    pub resource: ObjectId,
    pub offset: u64,
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootBufferViewKind {
    ConstantBuffer,
    ShaderResource,
    UnorderedAccess,
}

impl RootBufferViewKind {
    const fn code(self) -> u8 {
        match self {
            Self::ConstantBuffer => 0,
            Self::ShaderResource => 1,
            Self::UnorderedAccess => 2,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::ConstantBuffer),
            1 => Some(Self::ShaderResource),
            2 => Some(Self::UnorderedAccess),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexBufferView {
    pub resource: ObjectId,
    pub offset: u64,
    pub size: u32,
    pub stride: u32,
}

impl VertexBufferView {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.resource.raw());
        writer.u64(self.offset);
        writer.u32(self.size);
        writer.u32(self.stride);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
            size: reader.u32()?,
            stride: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexBufferView {
    pub resource: ObjectId,
    pub offset: u64,
    pub size: u32,
    pub format: u32,
}

impl IndexBufferView {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.resource.raw());
        writer.u64(self.offset);
        writer.u32(self.size);
        writer.u32(self.format);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
            size: reader.u32()?,
            format: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamOutputTarget {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: u64,
    pub filled_size_buffer: ObjectId,
    pub filled_size_offset: u64,
}

impl StreamOutputTarget {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.buffer.raw());
        writer.u64(self.offset);
        writer.u64(self.size);
        writer.u32(self.filled_size_buffer.raw());
        writer.u64(self.filled_size_offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
            size: reader.u64()?,
            filled_size_buffer: ObjectId::from_raw(reader.u32()?),
            filled_size_offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub top_left_x: f32,
    pub top_left_y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

impl Viewport {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.f32(self.top_left_x);
        writer.f32(self.top_left_y);
        writer.f32(self.width);
        writer.f32(self.height);
        writer.f32(self.min_depth);
        writer.f32(self.max_depth);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            top_left_x: reader.f32()?,
            top_left_y: reader.f32()?,
            width: reader.f32()?,
            height: reader.f32()?,
            min_depth: reader.f32()?,
            max_depth: reader.f32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.i32(self.left);
        writer.i32(self.top);
        writer.i32(self.right);
        writer.i32(self.bottom);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            left: reader.i32()?,
            top: reader.i32()?,
            right: reader.i32()?,
            bottom: reader.i32()?,
        })
    }
}

fn put_rects(writer: &mut Writer, rects: &[Rect]) -> Result<()> {
    writer.count(rects.len())?;
    for rect in rects {
        rect.encode(writer);
    }
    Ok(())
}

fn put_descriptor_ref(writer: &mut Writer, value: DescriptorRef) {
    value.encode_ref(writer);
}

fn put_optional_descriptor(writer: &mut Writer, value: Option<&Descriptor>) -> Result<()> {
    match value {
        Some(descriptor) => {
            writer.bool(true);
            descriptor.encode(writer)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_optional_descriptor(reader: &mut Reader<'_>) -> Result<Option<Box<Descriptor>>> {
    Ok(if reader.bool()? {
        Some(Box::new(Descriptor::decode(reader)?))
    } else {
        None
    })
}

fn get_descriptor_ref(reader: &mut Reader<'_>) -> Result<DescriptorRef> {
    DescriptorRef::decode_ref(reader)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RenderPassBeginningAccess {
    Discard,
    Preserve,
    Clear(ResourceClear),
    NoAccess,
    PreserveLocalRender {
        additional_width: u32,
        additional_height: u32,
    },
    PreserveLocalSrv {
        additional_width: u32,
        additional_height: u32,
    },
    PreserveLocalUav {
        additional_width: u32,
        additional_height: u32,
    },
}

impl RenderPassBeginningAccess {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Discard => writer.u8(0),
            Self::Preserve => writer.u8(1),
            Self::Clear(clear) => {
                writer.u8(2);
                clear.encode(writer);
            }
            Self::NoAccess => writer.u8(3),
            Self::PreserveLocalRender {
                additional_width,
                additional_height,
            } => {
                writer.u8(4);
                writer.u32(additional_width);
                writer.u32(additional_height);
            }
            Self::PreserveLocalSrv {
                additional_width,
                additional_height,
            } => {
                writer.u8(5);
                writer.u32(additional_width);
                writer.u32(additional_height);
            }
            Self::PreserveLocalUav {
                additional_width,
                additional_height,
            } => {
                writer.u8(6);
                writer.u32(additional_width);
                writer.u32(additional_height);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Discard),
            1 => Ok(Self::Preserve),
            2 => Ok(Self::Clear(ResourceClear::decode(reader)?)),
            3 => Ok(Self::NoAccess),
            4 => Ok(Self::PreserveLocalRender {
                additional_width: reader.u32()?,
                additional_height: reader.u32()?,
            }),
            5 => Ok(Self::PreserveLocalSrv {
                additional_width: reader.u32()?,
                additional_height: reader.u32()?,
            }),
            6 => Ok(Self::PreserveLocalUav {
                additional_width: reader.u32()?,
                additional_height: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d render pass beginning access",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderPassResolveSubresource {
    pub source_subresource: u32,
    pub destination_subresource: u32,
    pub destination_x: u32,
    pub destination_y: u32,
    pub source_rect: Rect,
}

impl RenderPassResolveSubresource {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.source_subresource);
        writer.u32(self.destination_subresource);
        writer.u32(self.destination_x);
        writer.u32(self.destination_y);
        self.source_rect.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            source_subresource: reader.u32()?,
            destination_subresource: reader.u32()?,
            destination_x: reader.u32()?,
            destination_y: reader.u32()?,
            source_rect: Rect::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPassResolve {
    pub source: ObjectId,
    pub destination: ObjectId,
    pub subresources: Vec<RenderPassResolveSubresource>,
    pub format: u32,
    pub mode: u32,
    pub preserve_source: bool,
}

impl RenderPassResolve {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.source.raw());
        writer.u32(self.destination.raw());
        writer.count(self.subresources.len())?;
        for subresource in &self.subresources {
            subresource.encode(writer);
        }
        writer.u32(self.format);
        writer.u32(self.mode);
        writer.bool(self.preserve_source);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let source = ObjectId::from_raw(reader.u32()?);
        let destination = ObjectId::from_raw(reader.u32()?);
        let count = reader.count()?;
        let mut subresources = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            subresources.push(RenderPassResolveSubresource::decode(reader)?);
        }
        Ok(Self {
            source,
            destination,
            subresources,
            format: reader.u32()?,
            mode: reader.u32()?,
            preserve_source: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenderPassEndingAccess {
    Discard,
    Preserve,
    Resolve(RenderPassResolve),
    NoAccess,
    PreserveLocalRender {
        additional_width: u32,
        additional_height: u32,
    },
    PreserveLocalSrv {
        additional_width: u32,
        additional_height: u32,
    },
    PreserveLocalUav {
        additional_width: u32,
        additional_height: u32,
    },
}

impl RenderPassEndingAccess {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Discard => writer.u8(0),
            Self::Preserve => writer.u8(1),
            Self::Resolve(resolve) => {
                writer.u8(2);
                resolve.encode(writer)?;
            }
            Self::NoAccess => writer.u8(3),
            Self::PreserveLocalRender {
                additional_width,
                additional_height,
            } => {
                writer.u8(4);
                writer.u32(*additional_width);
                writer.u32(*additional_height);
            }
            Self::PreserveLocalSrv {
                additional_width,
                additional_height,
            } => {
                writer.u8(5);
                writer.u32(*additional_width);
                writer.u32(*additional_height);
            }
            Self::PreserveLocalUav {
                additional_width,
                additional_height,
            } => {
                writer.u8(6);
                writer.u32(*additional_width);
                writer.u32(*additional_height);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Discard),
            1 => Ok(Self::Preserve),
            2 => Ok(Self::Resolve(RenderPassResolve::decode(reader)?)),
            3 => Ok(Self::NoAccess),
            4 => Ok(Self::PreserveLocalRender {
                additional_width: reader.u32()?,
                additional_height: reader.u32()?,
            }),
            5 => Ok(Self::PreserveLocalSrv {
                additional_width: reader.u32()?,
                additional_height: reader.u32()?,
            }),
            6 => Ok(Self::PreserveLocalUav {
                additional_width: reader.u32()?,
                additional_height: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d render pass ending access",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPassRenderTarget {
    pub view: DescriptorRef,
    pub beginning: RenderPassBeginningAccess,
    pub ending: RenderPassEndingAccess,
}

impl RenderPassRenderTarget {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_descriptor_ref(writer, self.view);
        self.beginning.encode(writer);
        self.ending.encode(writer)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            view: get_descriptor_ref(reader)?,
            beginning: RenderPassBeginningAccess::decode(reader)?,
            ending: RenderPassEndingAccess::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPassDepthStencil {
    pub view: DescriptorRef,
    pub depth_beginning: RenderPassBeginningAccess,
    pub depth_ending: RenderPassEndingAccess,
    pub stencil_beginning: RenderPassBeginningAccess,
    pub stencil_ending: RenderPassEndingAccess,
}

impl RenderPassDepthStencil {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_descriptor_ref(writer, self.view);
        self.depth_beginning.encode(writer);
        self.depth_ending.encode(writer)?;
        self.stencil_beginning.encode(writer);
        self.stencil_ending.encode(writer)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            view: get_descriptor_ref(reader)?,
            depth_beginning: RenderPassBeginningAccess::decode(reader)?,
            depth_ending: RenderPassEndingAccess::decode(reader)?,
            stencil_beginning: RenderPassBeginningAccess::decode(reader)?,
            stencil_ending: RenderPassEndingAccess::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtomicCopyDependency {
    pub resource: ObjectId,
    pub subresource: u32,
    pub range_begin: u64,
    pub range_end: u64,
}

impl AtomicCopyDependency {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.resource.raw());
        writer.u32(self.subresource);
        writer.u64(self.range_begin);
        writer.u64(self.range_end);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            subresource: reader.u32()?,
            range_begin: reader.u64()?,
            range_end: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscardRegion {
    pub rects: Vec<Rect>,
    pub first_subresource: u32,
    pub num_subresources: u32,
}

impl DiscardRegion {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.rects.len())?;
        for rect in &self.rects {
            rect.encode(writer);
        }
        writer.u32(self.first_subresource);
        writer.u32(self.num_subresources);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            rects: super::get_rects(reader)?,
            first_subresource: reader.u32()?,
            num_subresources: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferRegionCopy {
    pub destination: ObjectId,
    pub destination_offset: u64,
    pub source: ObjectId,
    pub source_offset: u64,
    pub size: u64,
}

impl BufferRegionCopy {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.destination.raw());
        writer.u64(self.destination_offset);
        writer.u32(self.source.raw());
        writer.u64(self.source_offset);
        writer.u64(self.size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: ObjectId::from_raw(reader.u32()?),
            destination_offset: reader.u64()?,
            source: ObjectId::from_raw(reader.u32()?),
            source_offset: reader.u64()?,
            size: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceCopyPair {
    pub destination: ObjectId,
    pub source: ObjectId,
}

impl ResourceCopyPair {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.destination.raw());
        writer.u32(self.source.raw());
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: ObjectId::from_raw(reader.u32()?),
            source: ObjectId::from_raw(reader.u32()?),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureCopyRegion {
    pub destination_x: u32,
    pub destination_y: u32,
    pub destination_z: u32,
    pub source_box: Option<Box3D>,
}

impl TextureCopyRegion {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.destination_x);
        writer.u32(self.destination_y);
        writer.u32(self.destination_z);
        match self.source_box {
            Some(source_box) => {
                writer.bool(true);
                source_box.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination_x: reader.u32()?,
            destination_y: reader.u32()?,
            destination_z: reader.u32()?,
            source_box: if reader.bool()? {
                Some(Box3D::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureCopyDesc {
    TextureToTexture {
        destination: ObjectId,
        destination_subresource: u32,
        source: ObjectId,
        source_subresource: u32,
    },
    BufferToTexture {
        buffer: ObjectId,
        texture: ObjectId,
        subresource: u32,
        offset: u64,
        footprint: SubresourceFootprint,
    },
    TextureToBuffer {
        buffer: ObjectId,
        texture: ObjectId,
        subresource: u32,
        offset: u64,
        footprint: SubresourceFootprint,
    },
}

impl TextureCopyDesc {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::TextureToTexture {
                destination,
                destination_subresource,
                source,
                source_subresource,
            } => {
                writer.u8(0);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
            }
            Self::BufferToTexture {
                buffer,
                texture,
                subresource,
                offset,
                footprint,
            } => {
                writer.u8(1);
                writer.u32(buffer.raw());
                writer.u32(texture.raw());
                writer.u32(*subresource);
                writer.u64(*offset);
                footprint.encode(writer);
            }
            Self::TextureToBuffer {
                buffer,
                texture,
                subresource,
                offset,
                footprint,
            } => {
                writer.u8(2);
                writer.u32(buffer.raw());
                writer.u32(texture.raw());
                writer.u32(*subresource);
                writer.u64(*offset);
                footprint.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        if tag == 0 {
            return Ok(Self::TextureToTexture {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
            });
        }
        if tag != 1 && tag != 2 {
            return Err(Error::UnknownTag {
                kind: "direct3d texture copy desc",
                value: u32::from(tag),
            });
        }
        let buffer = ObjectId::from_raw(reader.u32()?);
        let texture = ObjectId::from_raw(reader.u32()?);
        let subresource = reader.u32()?;
        let offset = reader.u64()?;
        let footprint = SubresourceFootprint::decode(reader)?;
        if tag == 1 {
            Ok(Self::BufferToTexture {
                buffer,
                texture,
                subresource,
                offset,
                footprint,
            })
        } else {
            Ok(Self::TextureToBuffer {
                buffer,
                texture,
                subresource,
                offset,
                footprint,
            })
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureCopyBatch {
    pub desc: TextureCopyDesc,
    pub regions: Vec<TextureCopyRegion>,
}

impl TextureCopyBatch {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.desc.encode(writer);
        writer.count(self.regions.len())?;
        for region in &self.regions {
            region.encode(writer);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let desc = TextureCopyDesc::decode(reader)?;
        let count = reader.count()?;
        let mut regions = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            regions.push(TextureCopyRegion::decode(reader)?);
        }
        Ok(Self { desc, regions })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceWait {
    pub fence: ObjectId,
    pub value: u64,
}

impl FenceWait {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.fence.raw());
        writer.u64(self.value);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            fence: ObjectId::from_raw(reader.u32()?),
            value: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinearAlgebraMatrixConversion {
    pub dest_size: u32,
    pub dest_layout: u32,
    pub dest_stride: u32,
    pub num_rows: u32,
    pub num_columns: u32,
    pub dest_data_type: u32,
    pub destination: BufferAddress,
    pub source: BufferAddress,
    pub source_size: u32,
    pub source_data_type: u32,
    pub source_layout: u32,
    pub source_stride: u32,
}

impl LinearAlgebraMatrixConversion {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.dest_size);
        writer.u32(self.dest_layout);
        writer.u32(self.dest_stride);
        writer.u32(self.num_rows);
        writer.u32(self.num_columns);
        writer.u32(self.dest_data_type);
        self.destination.encode(writer);
        self.source.encode(writer);
        writer.u32(self.source_size);
        writer.u32(self.source_data_type);
        writer.u32(self.source_layout);
        writer.u32(self.source_stride);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            dest_size: reader.u32()?,
            dest_layout: reader.u32()?,
            dest_stride: reader.u32()?,
            num_rows: reader.u32()?,
            num_columns: reader.u32()?,
            dest_data_type: reader.u32()?,
            destination: BufferAddress::decode(reader)?,
            source: BufferAddress::decode(reader)?,
            source_size: reader.u32()?,
            source_data_type: reader.u32()?,
            source_layout: reader.u32()?,
            source_stride: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundRenderTargetClear {
    pub slot: u32,
    pub clear_value: [u8; 16],
    pub regions: Option<Vec<Box3D>>,
}

impl BoundRenderTargetClear {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.slot);
        writer.bytes(&self.clear_value);
        match &self.regions {
            Some(regions) => {
                writer.bool(true);
                writer.count(regions.len())?;
                for region in regions {
                    region.encode(writer);
                }
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let slot = reader.u32()?;
        let clear_value = get_bytes16(reader)?;
        let regions = if reader.bool()? {
            let count = reader.count()?;
            let mut regions = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                regions.push(Box3D::decode(reader)?);
            }
            Some(regions)
        } else {
            None
        };
        Ok(Self {
            slot,
            clear_value,
            regions,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearTextureDesc {
    pub texture: ObjectId,
    pub subresource_index: u32,
    pub clear_value: [u8; 16],
    pub format: u32,
    pub region: Option<Box3D>,
}

impl ClearTextureDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.texture.raw());
        writer.u32(self.subresource_index);
        writer.bytes(&self.clear_value);
        writer.u32(self.format);
        match self.region {
            Some(region) => {
                writer.bool(true);
                region.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            texture: ObjectId::from_raw(reader.u32()?),
            subresource_index: reader.u32()?,
            clear_value: get_bytes16(reader)?,
            format: reader.u32()?,
            region: if reader.bool()? {
                Some(Box3D::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferFillDesc {
    pub buffer: ObjectId,
    pub offset: u64,
    pub fill_value: [u8; 16],
    pub format: u32,
    pub raw_pattern_size_in_bytes: u32,
    pub repeat_count: u32,
}

impl BufferFillDesc {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.buffer.raw());
        writer.u64(self.offset);
        writer.bytes(&self.fill_value);
        writer.u32(self.format);
        writer.u32(self.raw_pattern_size_in_bytes);
        writer.u32(self.repeat_count);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
            fill_value: get_bytes16(reader)?,
            format: reader.u32()?,
            raw_pattern_size_in_bytes: reader.u32()?,
            repeat_count: reader.u32()?,
        })
    }
}

fn get_bytes16(reader: &mut Reader<'_>) -> Result<[u8; 16]> {
    let mut bytes = [0u8; 16];
    for byte in &mut bytes {
        *byte = reader.u8()?;
    }
    Ok(bytes)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    CopyBufferRegion {
        destination: ObjectId,
        destination_offset: u64,
        source: ObjectId,
        source_offset: u64,
        size: u64,
    },
    Barrier(ResourceBarrier),
    CopyTextureRegion {
        destination: TextureCopyLocation,
        destination_x: u32,
        destination_y: u32,
        destination_z: u32,
        source: TextureCopyLocation,
        source_box: Option<Box3D>,
    },
    CopyResource {
        destination: ObjectId,
        source: ObjectId,
    },
    SetPipelineState {
        pipeline: Option<ObjectId>,
    },
    SetDescriptorHeaps {
        heaps: Vec<ObjectId>,
    },
    SetGraphicsRootSignature {
        root_signature: Option<ObjectId>,
    },
    SetComputeRootSignature {
        root_signature: Option<ObjectId>,
    },
    SetGraphicsRootDescriptorTable {
        root_parameter: u32,
        base: DescriptorRef,
    },
    SetComputeRootDescriptorTable {
        root_parameter: u32,
        base: DescriptorRef,
    },
    SetGraphicsRoot32BitConstant {
        root_parameter: u32,
        value: u32,
        offset: u32,
    },
    SetComputeRoot32BitConstant {
        root_parameter: u32,
        value: u32,
        offset: u32,
    },
    SetGraphicsRoot32BitConstants {
        root_parameter: u32,
        values: Vec<u32>,
        offset: u32,
    },
    SetComputeRoot32BitConstants {
        root_parameter: u32,
        values: Vec<u32>,
        offset: u32,
    },
    SetGraphicsRootBufferView {
        root_parameter: u32,
        kind: RootBufferViewKind,
        resource: ObjectId,
        offset: u64,
    },
    SetComputeRootBufferView {
        root_parameter: u32,
        kind: RootBufferViewKind,
        resource: ObjectId,
        offset: u64,
    },
    IASetPrimitiveTopology {
        topology: u32,
    },
    IASetVertexBuffers {
        start_slot: u32,
        views: Vec<VertexBufferView>,
    },
    IASetIndexBuffer {
        view: Option<IndexBufferView>,
    },
    RSSetViewports {
        viewports: Vec<Viewport>,
    },
    RSSetScissorRects {
        rects: Vec<Rect>,
    },
    OMSetBlendFactor {
        factor: [f32; 4],
    },
    OMSetStencilRef {
        value: u32,
    },
    OMSetRenderTargets {
        render_targets: Vec<DescriptorRef>,
        depth_stencil: Option<DescriptorRef>,
    },
    ClearDepthStencilView {
        view: DescriptorRef,
        flags: u32,
        depth: f32,
        stencil: u8,
        rects: Vec<Rect>,
    },
    ClearRenderTargetView {
        view: DescriptorRef,
        color: [f32; 4],
        rects: Vec<Rect>,
    },
    ClearUnorderedAccessViewUint {
        gpu_view: DescriptorRef,
        cpu_view: DescriptorRef,
        descriptor: Option<Box<Descriptor>>,
        resource: ObjectId,
        values: [u32; 4],
        rects: Vec<Rect>,
    },
    ClearUnorderedAccessViewFloat {
        gpu_view: DescriptorRef,
        cpu_view: DescriptorRef,
        descriptor: Option<Box<Descriptor>>,
        resource: ObjectId,
        values: [f32; 4],
        rects: Vec<Rect>,
    },
    DrawInstanced {
        vertex_count_per_instance: u32,
        instance_count: u32,
        start_vertex_location: u32,
        start_instance_location: u32,
    },
    DrawIndexedInstanced {
        index_count_per_instance: u32,
        instance_count: u32,
        start_index_location: u32,
        base_vertex_location: i32,
        start_instance_location: u32,
    },
    Dispatch {
        x: u32,
        y: u32,
        z: u32,
    },
    ResolveSubresource {
        destination: ObjectId,
        destination_subresource: u32,
        source: ObjectId,
        source_subresource: u32,
        format: u32,
    },
    ExecuteIndirect {
        command_signature: ObjectId,
        max_command_count: u32,
        argument_buffer: ObjectId,
        argument_buffer_offset: u64,
        count_buffer: Option<ObjectId>,
        count_buffer_offset: u64,
    },
    SOSetTargets {
        start_slot: u32,
        targets: Vec<StreamOutputTarget>,
    },
    BeginQuery {
        heap: ObjectId,
        query_type: u32,
        index: u32,
    },
    EndQuery {
        heap: ObjectId,
        query_type: u32,
        index: u32,
    },
    ResolveQueryData {
        heap: ObjectId,
        query_type: u32,
        start_index: u32,
        query_count: u32,
        destination: ObjectId,
        destination_offset: u64,
    },
    SetPredication {
        buffer: Option<ObjectId>,
        offset: u64,
        operation: u32,
    },
    Marker(Marker),
    CopyTiles {
        resource: ObjectId,
        start: super::queue::TileCoordinate,
        region_size: super::queue::TileRegionSize,
        buffer: ObjectId,
        buffer_offset: u64,
        flags: u32,
    },
    ClearState {
        pipeline: Option<ObjectId>,
    },
    EnhancedBarriers {
        barriers: Vec<EnhancedBarrier>,
    },
    OMSetDepthBounds {
        min_depth: f32,
        max_depth: f32,
    },
    SetSamplePositions {
        samples_per_pixel: u32,
        pixels: u32,
        positions: Vec<SamplePosition>,
    },
    ResolveSubresourceRegion {
        destination: ObjectId,
        destination_subresource: u32,
        destination_x: u32,
        destination_y: u32,
        source: ObjectId,
        source_subresource: u32,
        source_rect: Option<Rect>,
        format: u32,
        resolve_mode: u32,
    },
    SetViewInstanceMask {
        mask: u32,
    },
    RSSetShadingRate {
        base: u32,
        combiners: Option<[u32; 2]>,
    },
    RSSetShadingRateImage {
        resource: Option<ObjectId>,
    },
    DispatchMesh {
        x: u32,
        y: u32,
        z: u32,
    },
    WriteBufferImmediate {
        values: Vec<BufferImmediateWrite>,
        modes: Vec<u32>,
    },
    OMSetFrontAndBackStencilRef {
        front: u32,
        back: u32,
    },
    RSSetDepthBias {
        depth_bias: f32,
        depth_bias_clamp: f32,
        slope_scaled_depth_bias: f32,
    },
    IASetIndexBufferStripCutValue {
        value: u32,
    },
    SetStateObject {
        state_object: Option<ObjectId>,
    },
    BuildRaytracingAccelerationStructure {
        build: AccelerationStructureBuild,
    },
    EmitRaytracingPostbuildInfo {
        emit: AccelerationStructureEmit,
    },
    CopyRaytracingAccelerationStructure {
        copy: AccelerationStructureCopy,
    },
    DispatchRays {
        desc: DispatchRaysDesc,
    },
    SetProgram {
        program: SetProgram,
    },
    DispatchGraph {
        input: DispatchGraphInput,
    },
    BeginRenderPass {
        render_targets: Vec<RenderPassRenderTarget>,
        depth_stencil: Option<RenderPassDepthStencil>,
        flags: u32,
    },
    EndRenderPass,
    AtomicCopyBuffer {
        destination: ObjectId,
        destination_offset: u64,
        source: ObjectId,
        source_offset: u64,
        dependencies: Vec<AtomicCopyDependency>,
        wide: bool,
    },
    DiscardResource {
        resource: ObjectId,
        region: Option<DiscardRegion>,
    },
    InitializeMetaCommand {
        meta_command: ObjectId,
        payload: MetaCommandPayload,
    },
    ExecuteMetaCommand {
        meta_command: ObjectId,
        payload: MetaCommandPayload,
    },
    CopyBufferRegions {
        regions: Vec<BufferRegionCopy>,
    },
    CopyTextureRegions {
        copies: Vec<TextureCopyBatch>,
    },
    CopyResources {
        pairs: Vec<ResourceCopyPair>,
    },
    CopyTilesAsync {
        resource: ObjectId,
        start: super::queue::TileCoordinate,
        region_size: super::queue::TileRegionSize,
        buffer: ObjectId,
        buffer_offset: u64,
        flags: u32,
    },
    ResolveSubresourceRegionAsync {
        destination: ObjectId,
        destination_subresource: u32,
        destination_x: u32,
        destination_y: u32,
        source: ObjectId,
        source_subresource: u32,
        source_rect: Option<Rect>,
        format: u32,
        resolve_mode: u32,
    },
    ResolveQueryDataAsync {
        heap: ObjectId,
        query_type: u32,
        start_index: u32,
        query_count: u32,
        destination: ObjectId,
        destination_offset: u64,
    },
    ClearBoundDepthStencilView {
        flags: u32,
        depth: f32,
        stencil: u8,
        regions: Vec<Box3D>,
    },
    ClearBoundRenderTargetViews {
        targets: Vec<BoundRenderTargetClear>,
    },
    ClearTextureSubresources {
        clears: Vec<ClearTextureDesc>,
    },
    FillBuffers {
        fills: Vec<BufferFillDesc>,
    },
    FenceWaitBarrier {
        barriers: Vec<EnhancedBarrier>,
        fences: Vec<FenceWait>,
    },
    FenceSignalBarrier {
        barriers: Vec<EnhancedBarrier>,
        fence: ObjectId,
        value: u64,
    },
    LinearAlgebraMatrixConversion {
        conversions: Vec<LinearAlgebraMatrixConversion>,
    },
    CopyDescriptors {
        heap_type: u32,
        ranges: Vec<CopyDescriptorsRange>,
    },
    ExecuteIndirectRtasOperations {
        operations: Vec<RtAsOperationDesc>,
        flags: u32,
    },
    VideoDecodeFrame {
        decoder: ObjectId,
        output: super::VideoDecodeOutputArguments,
        input: super::VideoDecodeInputArguments,
    },
    VideoProcessFrames {
        processor: ObjectId,
        output: super::VideoProcessOutputArguments,
        inputs: Vec<super::VideoProcessInputArguments>,
    },
    VideoEstimateMotion {
        estimator: ObjectId,
        output: super::VideoMotionEstimatorOutput,
        input: super::VideoMotionEstimatorInput,
    },
    VideoResolveMotionVectorHeap {
        output: super::VideoResolveMotionVectorHeapOutput,
        input: super::VideoResolveMotionVectorHeapInput,
    },
    VideoEncodeFrame {
        encoder: ObjectId,
        heap: ObjectId,
        output: super::VideoEncoderOutputArguments,
        input: super::VideoEncoderInputArguments,
    },
    VideoEncodeFrame1 {
        encoder: ObjectId,
        heap: ObjectId,
        output: super::VideoEncoderOutputArguments1,
        input: super::VideoEncoderInputArguments1,
    },
    VideoResolveEncoderOutputMetadata {
        input: super::VideoEncoderResolveMetadataInput,
        output: super::VideoEncoderResolveMetadataOutput,
    },
    VideoResolveEncoderOutputMetadata1 {
        input: super::VideoEncoderResolveMetadataInput1,
        output: super::VideoEncoderResolveMetadataOutput1,
    },
    VideoResolveEncoderInputParamLayout {
        output: super::VideoEncoderResolveInputLayoutOutput,
        input: super::VideoEncoderResolveInputLayoutInput,
    },
    VideoInitializeExtensionCommand {
        extension_command: ObjectId,
        parameters: super::VideoParameterPayload,
    },
    VideoExecuteExtensionCommand {
        extension_command: ObjectId,
        parameters: super::VideoParameterPayload,
    },
    VideoSetProtectedSession {
        session: Option<ObjectId>,
    },
    DescriptorWrites {
        writes: Vec<super::DescriptorWrite>,
    },
}

impl Command {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::CopyBufferRegion {
                destination,
                destination_offset,
                source,
                source_offset,
                size,
            } => {
                writer.u8(0);
                writer.u32(destination.raw());
                writer.u64(*destination_offset);
                writer.u32(source.raw());
                writer.u64(*source_offset);
                writer.u64(*size);
            }
            Self::Barrier(barrier) => {
                writer.u8(1);
                barrier.encode(writer);
            }
            Self::CopyTextureRegion {
                destination,
                destination_x,
                destination_y,
                destination_z,
                source,
                source_box,
            } => {
                writer.u8(2);
                destination.encode(writer);
                writer.u32(*destination_x);
                writer.u32(*destination_y);
                writer.u32(*destination_z);
                source.encode(writer);
                match source_box {
                    Some(source_box) => {
                        writer.bool(true);
                        source_box.encode(writer);
                    }
                    None => writer.bool(false),
                }
            }
            Self::CopyResource {
                destination,
                source,
            } => {
                writer.u8(3);
                writer.u32(destination.raw());
                writer.u32(source.raw());
            }
            Self::SetPipelineState { pipeline } => {
                writer.u8(4);
                put_option_object(writer, *pipeline);
            }
            Self::SetDescriptorHeaps { heaps } => {
                writer.u8(5);
                writer.count(heaps.len())?;
                for heap in heaps {
                    writer.u32(heap.raw());
                }
            }
            Self::SetGraphicsRootSignature { root_signature } => {
                writer.u8(6);
                put_option_object(writer, *root_signature);
            }
            Self::SetComputeRootSignature { root_signature } => {
                writer.u8(7);
                put_option_object(writer, *root_signature);
            }
            Self::SetGraphicsRootDescriptorTable {
                root_parameter,
                base,
            } => {
                writer.u8(8);
                writer.u32(*root_parameter);
                put_descriptor_ref(writer, *base);
            }
            Self::SetComputeRootDescriptorTable {
                root_parameter,
                base,
            } => {
                writer.u8(9);
                writer.u32(*root_parameter);
                put_descriptor_ref(writer, *base);
            }
            Self::SetGraphicsRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => {
                writer.u8(10);
                writer.u32(*root_parameter);
                writer.u32(*value);
                writer.u32(*offset);
            }
            Self::SetComputeRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => {
                writer.u8(11);
                writer.u32(*root_parameter);
                writer.u32(*value);
                writer.u32(*offset);
            }
            Self::SetGraphicsRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => {
                writer.u8(12);
                writer.u32(*root_parameter);
                put_u32_slice(writer, values)?;
                writer.u32(*offset);
            }
            Self::SetComputeRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => {
                writer.u8(13);
                writer.u32(*root_parameter);
                put_u32_slice(writer, values)?;
                writer.u32(*offset);
            }
            Self::SetGraphicsRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                writer.u8(14);
                writer.u32(*root_parameter);
                writer.u8(kind.code());
                writer.u32(resource.raw());
                writer.u64(*offset);
            }
            Self::SetComputeRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                writer.u8(15);
                writer.u32(*root_parameter);
                writer.u8(kind.code());
                writer.u32(resource.raw());
                writer.u64(*offset);
            }
            Self::IASetPrimitiveTopology { topology } => {
                writer.u8(16);
                writer.u32(*topology);
            }
            Self::IASetVertexBuffers { start_slot, views } => {
                writer.u8(17);
                writer.u32(*start_slot);
                writer.count(views.len())?;
                for view in views {
                    view.encode(writer);
                }
            }
            Self::IASetIndexBuffer { view } => {
                writer.u8(18);
                match view {
                    Some(view) => {
                        writer.bool(true);
                        view.encode(writer);
                    }
                    None => writer.bool(false),
                }
            }
            Self::RSSetViewports { viewports } => {
                writer.u8(19);
                writer.count(viewports.len())?;
                for viewport in viewports {
                    viewport.encode(writer);
                }
            }
            Self::RSSetScissorRects { rects } => {
                writer.u8(20);
                put_rects(writer, rects)?;
            }
            Self::OMSetBlendFactor { factor } => {
                writer.u8(21);
                put_f32x4(writer, *factor);
            }
            Self::OMSetStencilRef { value } => {
                writer.u8(22);
                writer.u32(*value);
            }
            Self::OMSetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
                writer.u8(23);
                writer.count(render_targets.len())?;
                for target in render_targets {
                    put_descriptor_ref(writer, *target);
                }
                match depth_stencil {
                    Some(target) => {
                        writer.bool(true);
                        put_descriptor_ref(writer, *target);
                    }
                    None => writer.bool(false),
                }
            }
            Self::ClearDepthStencilView {
                view,
                flags,
                depth,
                stencil,
                rects,
            } => {
                writer.u8(24);
                put_descriptor_ref(writer, *view);
                writer.u32(*flags);
                writer.f32(*depth);
                writer.u8(*stencil);
                put_rects(writer, rects)?;
            }
            Self::ClearRenderTargetView { view, color, rects } => {
                writer.u8(25);
                put_descriptor_ref(writer, *view);
                put_f32x4(writer, *color);
                put_rects(writer, rects)?;
            }
            Self::ClearUnorderedAccessViewUint {
                gpu_view,
                cpu_view,
                descriptor,
                resource,
                values,
                rects,
            } => {
                writer.u8(29);
                put_descriptor_ref(writer, *gpu_view);
                put_descriptor_ref(writer, *cpu_view);
                put_optional_descriptor(writer, descriptor.as_deref())?;
                writer.u32(resource.raw());
                for value in values {
                    writer.u32(*value);
                }
                put_rects(writer, rects)?;
            }
            Self::ClearUnorderedAccessViewFloat {
                gpu_view,
                cpu_view,
                descriptor,
                resource,
                values,
                rects,
            } => {
                writer.u8(30);
                put_descriptor_ref(writer, *gpu_view);
                put_descriptor_ref(writer, *cpu_view);
                put_optional_descriptor(writer, descriptor.as_deref())?;
                writer.u32(resource.raw());
                put_f32x4(writer, *values);
                put_rects(writer, rects)?;
            }
            Self::DrawInstanced {
                vertex_count_per_instance,
                instance_count,
                start_vertex_location,
                start_instance_location,
            } => {
                writer.u8(26);
                writer.u32(*vertex_count_per_instance);
                writer.u32(*instance_count);
                writer.u32(*start_vertex_location);
                writer.u32(*start_instance_location);
            }
            Self::DrawIndexedInstanced {
                index_count_per_instance,
                instance_count,
                start_index_location,
                base_vertex_location,
                start_instance_location,
            } => {
                writer.u8(27);
                writer.u32(*index_count_per_instance);
                writer.u32(*instance_count);
                writer.u32(*start_index_location);
                writer.i32(*base_vertex_location);
                writer.u32(*start_instance_location);
            }
            Self::Dispatch { x, y, z } => {
                writer.u8(28);
                writer.u32(*x);
                writer.u32(*y);
                writer.u32(*z);
            }
            Self::ResolveSubresource {
                destination,
                destination_subresource,
                source,
                source_subresource,
                format,
            } => {
                writer.u8(31);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                writer.u32(*format);
            }
            Self::ExecuteIndirect {
                command_signature,
                max_command_count,
                argument_buffer,
                argument_buffer_offset,
                count_buffer,
                count_buffer_offset,
            } => {
                writer.u8(32);
                writer.u32(command_signature.raw());
                writer.u32(*max_command_count);
                writer.u32(argument_buffer.raw());
                writer.u64(*argument_buffer_offset);
                put_option_object(writer, *count_buffer);
                writer.u64(*count_buffer_offset);
            }
            Self::SOSetTargets {
                start_slot,
                targets,
            } => {
                writer.u8(33);
                writer.u32(*start_slot);
                writer.count(targets.len())?;
                for target in targets {
                    target.encode(writer);
                }
            }
            Self::BeginQuery {
                heap,
                query_type,
                index,
            } => {
                writer.u8(34);
                writer.u32(heap.raw());
                writer.u32(*query_type);
                writer.u32(*index);
            }
            Self::EndQuery {
                heap,
                query_type,
                index,
            } => {
                writer.u8(35);
                writer.u32(heap.raw());
                writer.u32(*query_type);
                writer.u32(*index);
            }
            Self::ResolveQueryData {
                heap,
                query_type,
                start_index,
                query_count,
                destination,
                destination_offset,
            } => {
                writer.u8(36);
                writer.u32(heap.raw());
                writer.u32(*query_type);
                writer.u32(*start_index);
                writer.u32(*query_count);
                writer.u32(destination.raw());
                writer.u64(*destination_offset);
            }
            Self::SetPredication {
                buffer,
                offset,
                operation,
            } => {
                writer.u8(37);
                put_option_object(writer, *buffer);
                writer.u64(*offset);
                writer.u32(*operation);
            }
            Self::Marker(marker) => {
                writer.u8(38);
                marker.encode(writer)?;
            }
            Self::CopyTiles {
                resource,
                start,
                region_size,
                buffer,
                buffer_offset,
                flags,
            } => {
                writer.u8(39);
                writer.u32(resource.raw());
                writer.u32(start.x);
                writer.u32(start.y);
                writer.u32(start.z);
                writer.u32(start.subresource);
                writer.u32(region_size.num_tiles);
                writer.bool(region_size.use_box);
                writer.u32(region_size.width);
                writer.u16(region_size.height);
                writer.u16(region_size.depth);
                writer.u32(buffer.raw());
                writer.u64(*buffer_offset);
                writer.u32(*flags);
            }
            Self::ClearState { pipeline } => {
                writer.u8(40);
                put_option_object(writer, *pipeline);
            }
            Self::EnhancedBarriers { barriers } => {
                writer.u8(41);
                writer.count(barriers.len())?;
                for barrier in barriers {
                    barrier.encode(writer);
                }
            }
            Self::OMSetDepthBounds {
                min_depth,
                max_depth,
            } => {
                writer.u8(42);
                writer.f32(*min_depth);
                writer.f32(*max_depth);
            }
            Self::SetSamplePositions {
                samples_per_pixel,
                pixels,
                positions,
            } => {
                writer.u8(43);
                writer.u32(*samples_per_pixel);
                writer.u32(*pixels);
                writer.count(positions.len())?;
                for position in positions {
                    writer.u8(position.x as u8);
                    writer.u8(position.y as u8);
                }
            }
            Self::ResolveSubresourceRegion {
                destination,
                destination_subresource,
                destination_x,
                destination_y,
                source,
                source_subresource,
                source_rect,
                format,
                resolve_mode,
            } => {
                writer.u8(44);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(*destination_x);
                writer.u32(*destination_y);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                match source_rect {
                    Some(rect) => {
                        writer.bool(true);
                        rect.encode(writer);
                    }
                    None => writer.bool(false),
                }
                writer.u32(*format);
                writer.u32(*resolve_mode);
            }
            Self::SetViewInstanceMask { mask } => {
                writer.u8(45);
                writer.u32(*mask);
            }
            Self::RSSetShadingRate { base, combiners } => {
                writer.u8(46);
                writer.u32(*base);
                match combiners {
                    Some(values) => {
                        writer.bool(true);
                        writer.u32(values[0]);
                        writer.u32(values[1]);
                    }
                    None => writer.bool(false),
                }
            }
            Self::RSSetShadingRateImage { resource } => {
                writer.u8(47);
                put_option_object(writer, *resource);
            }
            Self::DispatchMesh { x, y, z } => {
                writer.u8(48);
                writer.u32(*x);
                writer.u32(*y);
                writer.u32(*z);
            }
            Self::WriteBufferImmediate { values, modes } => {
                writer.u8(49);
                writer.count(values.len())?;
                for value in values {
                    writer.u32(value.resource.raw());
                    writer.u64(value.offset);
                    writer.u32(value.value);
                }
                put_u32_slice(writer, modes)?;
            }
            Self::OMSetFrontAndBackStencilRef { front, back } => {
                writer.u8(50);
                writer.u32(*front);
                writer.u32(*back);
            }
            Self::RSSetDepthBias {
                depth_bias,
                depth_bias_clamp,
                slope_scaled_depth_bias,
            } => {
                writer.u8(51);
                writer.f32(*depth_bias);
                writer.f32(*depth_bias_clamp);
                writer.f32(*slope_scaled_depth_bias);
            }
            Self::IASetIndexBufferStripCutValue { value } => {
                writer.u8(52);
                writer.u32(*value);
            }
            Self::SetStateObject { state_object } => {
                writer.u8(53);
                put_option_object(writer, *state_object);
            }
            Self::BuildRaytracingAccelerationStructure { build } => {
                writer.u8(54);
                build.encode(writer)?;
            }
            Self::EmitRaytracingPostbuildInfo { emit } => {
                writer.u8(55);
                emit.encode(writer)?;
            }
            Self::CopyRaytracingAccelerationStructure { copy } => {
                writer.u8(56);
                copy.encode(writer);
            }
            Self::DispatchRays { desc } => {
                writer.u8(57);
                desc.encode(writer);
            }
            Self::SetProgram { program } => {
                writer.u8(58);
                program.encode(writer);
            }
            Self::DispatchGraph { input } => {
                writer.u8(59);
                input.encode(writer)?;
            }
            Self::BeginRenderPass {
                render_targets,
                depth_stencil,
                flags,
            } => {
                writer.u8(60);
                writer.count(render_targets.len())?;
                for target in render_targets {
                    target.encode(writer)?;
                }
                match depth_stencil {
                    Some(depth_stencil) => {
                        writer.bool(true);
                        depth_stencil.encode(writer)?;
                    }
                    None => writer.bool(false),
                }
                writer.u32(*flags);
            }
            Self::EndRenderPass => {
                writer.u8(61);
            }
            Self::AtomicCopyBuffer {
                destination,
                destination_offset,
                source,
                source_offset,
                dependencies,
                wide,
            } => {
                writer.u8(62);
                writer.u32(destination.raw());
                writer.u64(*destination_offset);
                writer.u32(source.raw());
                writer.u64(*source_offset);
                writer.count(dependencies.len())?;
                for dependency in dependencies {
                    dependency.encode(writer);
                }
                writer.bool(*wide);
            }
            Self::DiscardResource { resource, region } => {
                writer.u8(63);
                writer.u32(resource.raw());
                match region {
                    Some(region) => {
                        writer.bool(true);
                        region.encode(writer)?;
                    }
                    None => writer.bool(false),
                }
            }
            Self::InitializeMetaCommand {
                meta_command,
                payload,
            } => {
                writer.u8(64);
                writer.u32(meta_command.raw());
                payload.encode(writer)?;
            }
            Self::ExecuteMetaCommand {
                meta_command,
                payload,
            } => {
                writer.u8(65);
                writer.u32(meta_command.raw());
                payload.encode(writer)?;
            }
            Self::CopyBufferRegions { regions } => {
                writer.u8(66);
                writer.count(regions.len())?;
                for region in regions {
                    region.encode(writer);
                }
            }
            Self::CopyTextureRegions { copies } => {
                writer.u8(67);
                writer.count(copies.len())?;
                for copy in copies {
                    copy.encode(writer)?;
                }
            }
            Self::CopyResources { pairs } => {
                writer.u8(68);
                writer.count(pairs.len())?;
                for pair in pairs {
                    pair.encode(writer);
                }
            }
            Self::CopyTilesAsync {
                resource,
                start,
                region_size,
                buffer,
                buffer_offset,
                flags,
            } => {
                writer.u8(69);
                writer.u32(resource.raw());
                writer.u32(start.x);
                writer.u32(start.y);
                writer.u32(start.z);
                writer.u32(start.subresource);
                writer.u32(region_size.num_tiles);
                writer.bool(region_size.use_box);
                writer.u32(region_size.width);
                writer.u16(region_size.height);
                writer.u16(region_size.depth);
                writer.u32(buffer.raw());
                writer.u64(*buffer_offset);
                writer.u32(*flags);
            }
            Self::ResolveSubresourceRegionAsync {
                destination,
                destination_subresource,
                destination_x,
                destination_y,
                source,
                source_subresource,
                source_rect,
                format,
                resolve_mode,
            } => {
                writer.u8(70);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(*destination_x);
                writer.u32(*destination_y);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                match source_rect {
                    Some(rect) => {
                        writer.bool(true);
                        rect.encode(writer);
                    }
                    None => writer.bool(false),
                }
                writer.u32(*format);
                writer.u32(*resolve_mode);
            }
            Self::ResolveQueryDataAsync {
                heap,
                query_type,
                start_index,
                query_count,
                destination,
                destination_offset,
            } => {
                writer.u8(71);
                writer.u32(heap.raw());
                writer.u32(*query_type);
                writer.u32(*start_index);
                writer.u32(*query_count);
                writer.u32(destination.raw());
                writer.u64(*destination_offset);
            }
            Self::ClearBoundDepthStencilView {
                flags,
                depth,
                stencil,
                regions,
            } => {
                writer.u8(72);
                writer.u32(*flags);
                writer.f32(*depth);
                writer.u8(*stencil);
                writer.count(regions.len())?;
                for region in regions {
                    region.encode(writer);
                }
            }
            Self::ClearBoundRenderTargetViews { targets } => {
                writer.u8(73);
                writer.count(targets.len())?;
                for target in targets {
                    target.encode(writer)?;
                }
            }
            Self::ClearTextureSubresources { clears } => {
                writer.u8(74);
                writer.count(clears.len())?;
                for clear in clears {
                    clear.encode(writer);
                }
            }
            Self::FillBuffers { fills } => {
                writer.u8(75);
                writer.count(fills.len())?;
                for fill in fills {
                    fill.encode(writer);
                }
            }
            Self::FenceWaitBarrier { barriers, fences } => {
                writer.u8(76);
                writer.count(barriers.len())?;
                for barrier in barriers {
                    barrier.encode(writer);
                }
                writer.count(fences.len())?;
                for fence in fences {
                    fence.encode(writer);
                }
            }
            Self::FenceSignalBarrier {
                barriers,
                fence,
                value,
            } => {
                writer.u8(77);
                writer.count(barriers.len())?;
                for barrier in barriers {
                    barrier.encode(writer);
                }
                writer.u32(fence.raw());
                writer.u64(*value);
            }
            Self::LinearAlgebraMatrixConversion { conversions } => {
                writer.u8(78);
                writer.count(conversions.len())?;
                for conversion in conversions {
                    conversion.encode(writer);
                }
            }
            Self::CopyDescriptors { heap_type, ranges } => {
                writer.u8(79);
                writer.u32(*heap_type);
                writer.count(ranges.len())?;
                for range in ranges {
                    range.encode(writer);
                }
            }
            Self::ExecuteIndirectRtasOperations { operations, flags } => {
                writer.u8(80);
                writer.count(operations.len())?;
                for operation in operations {
                    operation.encode(writer)?;
                }
                writer.u32(*flags);
            }
            Self::VideoDecodeFrame {
                decoder,
                output,
                input,
            } => {
                writer.u8(81);
                writer.u32(decoder.raw());
                super::video::encode_decode_output(output, writer)?;
                super::video::encode_decode_input(input, writer)?;
            }
            Self::VideoProcessFrames {
                processor,
                output,
                inputs,
            } => {
                writer.u8(82);
                writer.u32(processor.raw());
                super::video::encode_process_output(output, writer)?;
                writer.count(inputs.len())?;
                for input in inputs {
                    super::video::encode_process_input(input, writer)?;
                }
            }
            Self::VideoEstimateMotion {
                estimator,
                output,
                input,
            } => {
                writer.u8(83);
                writer.u32(estimator.raw());
                super::video::encode_motion_output(output, writer);
                super::video::encode_motion_input(input, writer);
            }
            Self::VideoResolveMotionVectorHeap { output, input } => {
                writer.u8(84);
                super::video::encode_resolve_motion_output(output, writer);
                super::video::encode_resolve_motion_input(input, writer);
            }
            Self::VideoEncodeFrame {
                encoder,
                heap,
                output,
                input,
            } => {
                writer.u8(85);
                writer.u32(encoder.raw());
                writer.u32(heap.raw());
                super::video::encode_encode_output(output, writer)?;
                super::video::encode_encode_input(input, writer)?;
            }
            Self::VideoEncodeFrame1 {
                encoder,
                heap,
                output,
                input,
            } => {
                writer.u8(86);
                writer.u32(encoder.raw());
                writer.u32(heap.raw());
                super::video::encode_encode_output1(output, writer)?;
                super::video::encode_encode_input1(input, writer)?;
            }
            Self::VideoResolveEncoderOutputMetadata { input, output } => {
                writer.u8(87);
                super::video::encode_resolve_metadata_input(input, writer);
                super::video::encode_resolve_metadata_output(output, writer);
            }
            Self::VideoResolveEncoderOutputMetadata1 { input, output } => {
                writer.u8(88);
                super::video::encode_resolve_metadata_input1(input, writer);
                super::video::encode_resolve_metadata_output1(output, writer);
            }
            Self::VideoResolveEncoderInputParamLayout { output, input } => {
                writer.u8(89);
                super::video::encode_resolve_input_layout_output(output, writer);
                super::video::encode_resolve_input_layout_input(input, writer)?;
            }
            Self::VideoInitializeExtensionCommand {
                extension_command,
                parameters,
            } => {
                writer.u8(90);
                writer.u32(extension_command.raw());
                parameters.encode(writer)?;
            }
            Self::VideoExecuteExtensionCommand {
                extension_command,
                parameters,
            } => {
                writer.u8(91);
                writer.u32(extension_command.raw());
                parameters.encode(writer)?;
            }
            Self::VideoSetProtectedSession { session } => {
                writer.u8(92);
                put_option_object(writer, *session);
            }
            Self::DescriptorWrites { writes } => {
                writer.u8(93);
                writer.count(writes.len())?;
                for write in writes {
                    write.encode(writer)?;
                }
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        match tag {
            0 => Ok(Self::CopyBufferRegion {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_offset: reader.u64()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_offset: reader.u64()?,
                size: reader.u64()?,
            }),
            1 => Ok(Self::Barrier(ResourceBarrier::decode(reader)?)),
            2 => {
                let destination = TextureCopyLocation::decode(reader)?;
                let destination_x = reader.u32()?;
                let destination_y = reader.u32()?;
                let destination_z = reader.u32()?;
                let source = TextureCopyLocation::decode(reader)?;
                let source_box = if reader.bool()? {
                    Some(Box3D::decode(reader)?)
                } else {
                    None
                };
                Ok(Self::CopyTextureRegion {
                    destination,
                    destination_x,
                    destination_y,
                    destination_z,
                    source,
                    source_box,
                })
            }
            3 => Ok(Self::CopyResource {
                destination: ObjectId::from_raw(reader.u32()?),
                source: ObjectId::from_raw(reader.u32()?),
            }),
            4 => Ok(Self::SetPipelineState {
                pipeline: get_option_object(reader)?,
            }),
            5 => {
                let count = reader.count()?;
                let mut heaps = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    heaps.push(ObjectId::from_raw(reader.u32()?));
                }
                Ok(Self::SetDescriptorHeaps { heaps })
            }
            6 => Ok(Self::SetGraphicsRootSignature {
                root_signature: get_option_object(reader)?,
            }),
            7 => Ok(Self::SetComputeRootSignature {
                root_signature: get_option_object(reader)?,
            }),
            8 => Ok(Self::SetGraphicsRootDescriptorTable {
                root_parameter: reader.u32()?,
                base: get_descriptor_ref(reader)?,
            }),
            9 => Ok(Self::SetComputeRootDescriptorTable {
                root_parameter: reader.u32()?,
                base: get_descriptor_ref(reader)?,
            }),
            10 => Ok(Self::SetGraphicsRoot32BitConstant {
                root_parameter: reader.u32()?,
                value: reader.u32()?,
                offset: reader.u32()?,
            }),
            11 => Ok(Self::SetComputeRoot32BitConstant {
                root_parameter: reader.u32()?,
                value: reader.u32()?,
                offset: reader.u32()?,
            }),
            12 => Ok(Self::SetGraphicsRoot32BitConstants {
                root_parameter: reader.u32()?,
                values: get_u32_slice(reader)?,
                offset: reader.u32()?,
            }),
            13 => Ok(Self::SetComputeRoot32BitConstants {
                root_parameter: reader.u32()?,
                values: get_u32_slice(reader)?,
                offset: reader.u32()?,
            }),
            14 | 15 => {
                let root_parameter = reader.u32()?;
                let code = reader.u8()?;
                let kind = RootBufferViewKind::from_code(code).ok_or(Error::UnknownTag {
                    kind: "direct3d root buffer view kind",
                    value: u32::from(code),
                })?;
                let resource = ObjectId::from_raw(reader.u32()?);
                let offset = reader.u64()?;
                if tag == 14 {
                    Ok(Self::SetGraphicsRootBufferView {
                        root_parameter,
                        kind,
                        resource,
                        offset,
                    })
                } else {
                    Ok(Self::SetComputeRootBufferView {
                        root_parameter,
                        kind,
                        resource,
                        offset,
                    })
                }
            }
            16 => Ok(Self::IASetPrimitiveTopology {
                topology: reader.u32()?,
            }),
            17 => {
                let start_slot = reader.u32()?;
                let count = reader.count()?;
                let mut views = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    views.push(VertexBufferView::decode(reader)?);
                }
                Ok(Self::IASetVertexBuffers { start_slot, views })
            }
            18 => Ok(Self::IASetIndexBuffer {
                view: if reader.bool()? {
                    Some(IndexBufferView::decode(reader)?)
                } else {
                    None
                },
            }),
            19 => {
                let count = reader.count()?;
                let mut viewports = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    viewports.push(Viewport::decode(reader)?);
                }
                Ok(Self::RSSetViewports { viewports })
            }
            20 => Ok(Self::RSSetScissorRects {
                rects: super::get_rects(reader)?,
            }),
            21 => Ok(Self::OMSetBlendFactor {
                factor: get_f32x4(reader)?,
            }),
            22 => Ok(Self::OMSetStencilRef {
                value: reader.u32()?,
            }),
            23 => {
                let count = reader.count()?;
                let mut render_targets = Vec::with_capacity(count.min(16));
                for _ in 0..count {
                    render_targets.push(get_descriptor_ref(reader)?);
                }
                let depth_stencil = if reader.bool()? {
                    Some(get_descriptor_ref(reader)?)
                } else {
                    None
                };
                Ok(Self::OMSetRenderTargets {
                    render_targets,
                    depth_stencil,
                })
            }
            24 => Ok(Self::ClearDepthStencilView {
                view: get_descriptor_ref(reader)?,
                flags: reader.u32()?,
                depth: reader.f32()?,
                stencil: reader.u8()?,
                rects: super::get_rects(reader)?,
            }),
            25 => Ok(Self::ClearRenderTargetView {
                view: get_descriptor_ref(reader)?,
                color: get_f32x4(reader)?,
                rects: super::get_rects(reader)?,
            }),
            26 => Ok(Self::DrawInstanced {
                vertex_count_per_instance: reader.u32()?,
                instance_count: reader.u32()?,
                start_vertex_location: reader.u32()?,
                start_instance_location: reader.u32()?,
            }),
            27 => Ok(Self::DrawIndexedInstanced {
                index_count_per_instance: reader.u32()?,
                instance_count: reader.u32()?,
                start_index_location: reader.u32()?,
                base_vertex_location: reader.i32()?,
                start_instance_location: reader.u32()?,
            }),
            28 => Ok(Self::Dispatch {
                x: reader.u32()?,
                y: reader.u32()?,
                z: reader.u32()?,
            }),
            29 => Ok(Self::ClearUnorderedAccessViewUint {
                gpu_view: get_descriptor_ref(reader)?,
                cpu_view: get_descriptor_ref(reader)?,
                descriptor: get_optional_descriptor(reader)?,
                resource: ObjectId::from_raw(reader.u32()?),
                values: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
                rects: super::get_rects(reader)?,
            }),
            30 => Ok(Self::ClearUnorderedAccessViewFloat {
                gpu_view: get_descriptor_ref(reader)?,
                cpu_view: get_descriptor_ref(reader)?,
                descriptor: get_optional_descriptor(reader)?,
                resource: ObjectId::from_raw(reader.u32()?),
                values: get_f32x4(reader)?,
                rects: super::get_rects(reader)?,
            }),
            31 => Ok(Self::ResolveSubresource {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                format: reader.u32()?,
            }),
            32 => Ok(Self::ExecuteIndirect {
                command_signature: ObjectId::from_raw(reader.u32()?),
                max_command_count: reader.u32()?,
                argument_buffer: ObjectId::from_raw(reader.u32()?),
                argument_buffer_offset: reader.u64()?,
                count_buffer: get_option_object(reader)?,
                count_buffer_offset: reader.u64()?,
            }),
            33 => {
                let start_slot = reader.u32()?;
                let count = reader.count()?;
                let mut targets = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    targets.push(StreamOutputTarget::decode(reader)?);
                }
                Ok(Self::SOSetTargets {
                    start_slot,
                    targets,
                })
            }
            34 => Ok(Self::BeginQuery {
                heap: ObjectId::from_raw(reader.u32()?),
                query_type: reader.u32()?,
                index: reader.u32()?,
            }),
            35 => Ok(Self::EndQuery {
                heap: ObjectId::from_raw(reader.u32()?),
                query_type: reader.u32()?,
                index: reader.u32()?,
            }),
            36 => Ok(Self::ResolveQueryData {
                heap: ObjectId::from_raw(reader.u32()?),
                query_type: reader.u32()?,
                start_index: reader.u32()?,
                query_count: reader.u32()?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_offset: reader.u64()?,
            }),
            37 => Ok(Self::SetPredication {
                buffer: get_option_object(reader)?,
                offset: reader.u64()?,
                operation: reader.u32()?,
            }),
            38 => Ok(Self::Marker(Marker::decode(reader)?)),
            39 => {
                let resource = ObjectId::from_raw(reader.u32()?);
                let start = super::queue::TileCoordinate {
                    x: reader.u32()?,
                    y: reader.u32()?,
                    z: reader.u32()?,
                    subresource: reader.u32()?,
                };
                let region_size = super::queue::TileRegionSize {
                    num_tiles: reader.u32()?,
                    use_box: reader.bool()?,
                    width: reader.u32()?,
                    height: reader.u16()?,
                    depth: reader.u16()?,
                };
                Ok(Self::CopyTiles {
                    resource,
                    start,
                    region_size,
                    buffer: ObjectId::from_raw(reader.u32()?),
                    buffer_offset: reader.u64()?,
                    flags: reader.u32()?,
                })
            }
            40 => Ok(Self::ClearState {
                pipeline: get_option_object(reader)?,
            }),
            41 => {
                let count = reader.count()?;
                let mut barriers = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    barriers.push(EnhancedBarrier::decode(reader)?);
                }
                Ok(Self::EnhancedBarriers { barriers })
            }
            42 => Ok(Self::OMSetDepthBounds {
                min_depth: reader.f32()?,
                max_depth: reader.f32()?,
            }),
            43 => {
                let samples_per_pixel = reader.u32()?;
                let pixels = reader.u32()?;
                let count = reader.count()?;
                let mut positions = Vec::with_capacity(count.min(1 << 20));
                for _ in 0..count {
                    positions.push(SamplePosition {
                        x: reader.u8()? as i8,
                        y: reader.u8()? as i8,
                    });
                }
                Ok(Self::SetSamplePositions {
                    samples_per_pixel,
                    pixels,
                    positions,
                })
            }
            44 => Ok(Self::ResolveSubresourceRegion {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_x: reader.u32()?,
                destination_y: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                source_rect: if reader.bool()? {
                    Some(Rect::decode(reader)?)
                } else {
                    None
                },
                format: reader.u32()?,
                resolve_mode: reader.u32()?,
            }),
            45 => Ok(Self::SetViewInstanceMask {
                mask: reader.u32()?,
            }),
            46 => Ok(Self::RSSetShadingRate {
                base: reader.u32()?,
                combiners: if reader.bool()? {
                    Some([reader.u32()?, reader.u32()?])
                } else {
                    None
                },
            }),
            47 => Ok(Self::RSSetShadingRateImage {
                resource: get_option_object(reader)?,
            }),
            48 => Ok(Self::DispatchMesh {
                x: reader.u32()?,
                y: reader.u32()?,
                z: reader.u32()?,
            }),
            49 => {
                let count = reader.count()?;
                let mut values = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    values.push(BufferImmediateWrite {
                        resource: ObjectId::from_raw(reader.u32()?),
                        offset: reader.u64()?,
                        value: reader.u32()?,
                    });
                }
                let modes = get_u32_slice(reader)?;
                Ok(Self::WriteBufferImmediate { values, modes })
            }
            50 => Ok(Self::OMSetFrontAndBackStencilRef {
                front: reader.u32()?,
                back: reader.u32()?,
            }),
            51 => Ok(Self::RSSetDepthBias {
                depth_bias: reader.f32()?,
                depth_bias_clamp: reader.f32()?,
                slope_scaled_depth_bias: reader.f32()?,
            }),
            52 => Ok(Self::IASetIndexBufferStripCutValue {
                value: reader.u32()?,
            }),
            53 => Ok(Self::SetStateObject {
                state_object: get_option_object(reader)?,
            }),
            54 => Ok(Self::BuildRaytracingAccelerationStructure {
                build: AccelerationStructureBuild::decode(reader)?,
            }),
            55 => Ok(Self::EmitRaytracingPostbuildInfo {
                emit: AccelerationStructureEmit::decode(reader)?,
            }),
            56 => Ok(Self::CopyRaytracingAccelerationStructure {
                copy: AccelerationStructureCopy::decode(reader)?,
            }),
            57 => Ok(Self::DispatchRays {
                desc: DispatchRaysDesc::decode(reader)?,
            }),
            58 => Ok(Self::SetProgram {
                program: SetProgram::decode(reader)?,
            }),
            59 => Ok(Self::DispatchGraph {
                input: DispatchGraphInput::decode(reader)?,
            }),
            60 => {
                let count = reader.count()?;
                let mut render_targets = Vec::with_capacity(count.min(8));
                for _ in 0..count {
                    render_targets.push(RenderPassRenderTarget::decode(reader)?);
                }
                let depth_stencil = if reader.bool()? {
                    Some(RenderPassDepthStencil::decode(reader)?)
                } else {
                    None
                };
                Ok(Self::BeginRenderPass {
                    render_targets,
                    depth_stencil,
                    flags: reader.u32()?,
                })
            }
            61 => Ok(Self::EndRenderPass),
            62 => {
                let destination = ObjectId::from_raw(reader.u32()?);
                let destination_offset = reader.u64()?;
                let source = ObjectId::from_raw(reader.u32()?);
                let source_offset = reader.u64()?;
                let count = reader.count()?;
                let mut dependencies = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    dependencies.push(AtomicCopyDependency::decode(reader)?);
                }
                Ok(Self::AtomicCopyBuffer {
                    destination,
                    destination_offset,
                    source,
                    source_offset,
                    dependencies,
                    wide: reader.bool()?,
                })
            }
            63 => Ok(Self::DiscardResource {
                resource: ObjectId::from_raw(reader.u32()?),
                region: if reader.bool()? {
                    Some(DiscardRegion::decode(reader)?)
                } else {
                    None
                },
            }),
            64 => Ok(Self::InitializeMetaCommand {
                meta_command: ObjectId::from_raw(reader.u32()?),
                payload: MetaCommandPayload::decode(reader)?,
            }),
            65 => Ok(Self::ExecuteMetaCommand {
                meta_command: ObjectId::from_raw(reader.u32()?),
                payload: MetaCommandPayload::decode(reader)?,
            }),
            66 => {
                let count = reader.count()?;
                let mut regions = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    regions.push(BufferRegionCopy::decode(reader)?);
                }
                Ok(Self::CopyBufferRegions { regions })
            }
            67 => {
                let count = reader.count()?;
                let mut copies = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    copies.push(TextureCopyBatch::decode(reader)?);
                }
                Ok(Self::CopyTextureRegions { copies })
            }
            68 => {
                let count = reader.count()?;
                let mut pairs = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    pairs.push(ResourceCopyPair::decode(reader)?);
                }
                Ok(Self::CopyResources { pairs })
            }
            69 => {
                let resource = ObjectId::from_raw(reader.u32()?);
                let start = super::queue::TileCoordinate {
                    x: reader.u32()?,
                    y: reader.u32()?,
                    z: reader.u32()?,
                    subresource: reader.u32()?,
                };
                let region_size = super::queue::TileRegionSize {
                    num_tiles: reader.u32()?,
                    use_box: reader.bool()?,
                    width: reader.u32()?,
                    height: reader.u16()?,
                    depth: reader.u16()?,
                };
                Ok(Self::CopyTilesAsync {
                    resource,
                    start,
                    region_size,
                    buffer: ObjectId::from_raw(reader.u32()?),
                    buffer_offset: reader.u64()?,
                    flags: reader.u32()?,
                })
            }
            70 => Ok(Self::ResolveSubresourceRegionAsync {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_x: reader.u32()?,
                destination_y: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                source_rect: if reader.bool()? {
                    Some(Rect::decode(reader)?)
                } else {
                    None
                },
                format: reader.u32()?,
                resolve_mode: reader.u32()?,
            }),
            71 => Ok(Self::ResolveQueryDataAsync {
                heap: ObjectId::from_raw(reader.u32()?),
                query_type: reader.u32()?,
                start_index: reader.u32()?,
                query_count: reader.u32()?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_offset: reader.u64()?,
            }),
            72 => {
                let flags = reader.u32()?;
                let depth = reader.f32()?;
                let stencil = reader.u8()?;
                let count = reader.count()?;
                let mut regions = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    regions.push(Box3D::decode(reader)?);
                }
                Ok(Self::ClearBoundDepthStencilView {
                    flags,
                    depth,
                    stencil,
                    regions,
                })
            }
            73 => {
                let count = reader.count()?;
                let mut targets = Vec::with_capacity(count.min(8));
                for _ in 0..count {
                    targets.push(BoundRenderTargetClear::decode(reader)?);
                }
                Ok(Self::ClearBoundRenderTargetViews { targets })
            }
            74 => {
                let count = reader.count()?;
                let mut clears = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    clears.push(ClearTextureDesc::decode(reader)?);
                }
                Ok(Self::ClearTextureSubresources { clears })
            }
            75 => {
                let count = reader.count()?;
                let mut fills = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    fills.push(BufferFillDesc::decode(reader)?);
                }
                Ok(Self::FillBuffers { fills })
            }
            76 => {
                let barrier_count = reader.count()?;
                let mut barriers = Vec::with_capacity(barrier_count.min(1 << 16));
                for _ in 0..barrier_count {
                    barriers.push(EnhancedBarrier::decode(reader)?);
                }
                let fence_count = reader.count()?;
                let mut fences = Vec::with_capacity(fence_count.min(1 << 16));
                for _ in 0..fence_count {
                    fences.push(FenceWait::decode(reader)?);
                }
                Ok(Self::FenceWaitBarrier { barriers, fences })
            }
            77 => {
                let barrier_count = reader.count()?;
                let mut barriers = Vec::with_capacity(barrier_count.min(1 << 16));
                for _ in 0..barrier_count {
                    barriers.push(EnhancedBarrier::decode(reader)?);
                }
                Ok(Self::FenceSignalBarrier {
                    barriers,
                    fence: ObjectId::from_raw(reader.u32()?),
                    value: reader.u64()?,
                })
            }
            78 => {
                let count = reader.count()?;
                let mut conversions = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    conversions.push(LinearAlgebraMatrixConversion::decode(reader)?);
                }
                Ok(Self::LinearAlgebraMatrixConversion { conversions })
            }
            79 => {
                let heap_type = reader.u32()?;
                let count = reader.count()?;
                let mut ranges = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    ranges.push(CopyDescriptorsRange::decode(reader)?);
                }
                Ok(Self::CopyDescriptors { heap_type, ranges })
            }
            80 => {
                let count = reader.count()?;
                let mut operations = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    operations.push(RtAsOperationDesc::decode(reader)?);
                }
                Ok(Self::ExecuteIndirectRtasOperations {
                    operations,
                    flags: reader.u32()?,
                })
            }
            81 => Ok(Self::VideoDecodeFrame {
                decoder: ObjectId::from_raw(reader.u32()?),
                output: super::video::decode_decode_output(reader)?,
                input: super::video::decode_decode_input(reader)?,
            }),
            82 => {
                let processor = ObjectId::from_raw(reader.u32()?);
                let output = super::video::decode_process_output(reader)?;
                let count = reader.count()?;
                let mut inputs = Vec::with_capacity(count.min(8));
                for _ in 0..count {
                    inputs.push(super::video::decode_process_input(reader)?);
                }
                Ok(Self::VideoProcessFrames {
                    processor,
                    output,
                    inputs,
                })
            }
            83 => Ok(Self::VideoEstimateMotion {
                estimator: ObjectId::from_raw(reader.u32()?),
                output: super::video::decode_motion_output(reader)?,
                input: super::video::decode_motion_input(reader)?,
            }),
            84 => Ok(Self::VideoResolveMotionVectorHeap {
                output: super::video::decode_resolve_motion_output(reader)?,
                input: super::video::decode_resolve_motion_input(reader)?,
            }),
            85 => Ok(Self::VideoEncodeFrame {
                encoder: ObjectId::from_raw(reader.u32()?),
                heap: ObjectId::from_raw(reader.u32()?),
                output: super::video::decode_encode_output(reader)?,
                input: super::video::decode_encode_input(reader)?,
            }),
            86 => Ok(Self::VideoEncodeFrame1 {
                encoder: ObjectId::from_raw(reader.u32()?),
                heap: ObjectId::from_raw(reader.u32()?),
                output: super::video::decode_encode_output1(reader)?,
                input: super::video::decode_encode_input1(reader)?,
            }),
            87 => Ok(Self::VideoResolveEncoderOutputMetadata {
                input: super::video::decode_resolve_metadata_input(reader)?,
                output: super::video::decode_resolve_metadata_output(reader)?,
            }),
            88 => Ok(Self::VideoResolveEncoderOutputMetadata1 {
                input: super::video::decode_resolve_metadata_input1(reader)?,
                output: super::video::decode_resolve_metadata_output1(reader)?,
            }),
            89 => Ok(Self::VideoResolveEncoderInputParamLayout {
                output: super::video::decode_resolve_input_layout_output(reader)?,
                input: super::video::decode_resolve_input_layout_input(reader)?,
            }),
            90 => Ok(Self::VideoInitializeExtensionCommand {
                extension_command: ObjectId::from_raw(reader.u32()?),
                parameters: super::VideoParameterPayload::decode(reader)?,
            }),
            91 => Ok(Self::VideoExecuteExtensionCommand {
                extension_command: ObjectId::from_raw(reader.u32()?),
                parameters: super::VideoParameterPayload::decode(reader)?,
            }),
            92 => Ok(Self::VideoSetProtectedSession {
                session: get_option_object(reader)?,
            }),
            93 => {
                let count = reader.count()?;
                let mut writes = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    writes.push(super::DescriptorWrite::decode(reader)?);
                }
                Ok(Self::DescriptorWrites { writes })
            }
            value => Err(Error::UnknownTag {
                kind: "direct3d command",
                value: u32::from(value),
            }),
        }
    }
}
