use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use super::command::Command;
use super::{get_option_object, put_option_object};
use crate::direct3d::Box3D;
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueDesc {
    pub queue_type: u32,
    pub priority: i32,
    pub flags: u32,
    pub node_mask: u32,
}

impl QueueDesc {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.queue_type);
        writer.i32(self.priority);
        writer.u32(self.flags);
        writer.u32(self.node_mask);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            queue_type: reader.u32()?,
            priority: reader.i32()?,
            flags: reader.u32()?,
            node_mask: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceDesc {
    pub initial_value: u64,
    pub flags: u32,
}

impl FenceDesc {
    pub fn encode(self, writer: &mut Writer) {
        writer.u64(self.initial_value);
        writer.u32(self.flags);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            initial_value: reader.u64()?,
            flags: reader.u32()?,
        })
    }
}

pub const SYNTHETIC_MARKER_METADATA: u32 = 0x4744_4255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    Set,
    Begin,
    End,
}

impl MarkerKind {
    const fn code(self) -> u8 {
        match self {
            Self::Set => 0,
            Self::Begin => 1,
            Self::End => 2,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Set),
            1 => Some(Self::Begin),
            2 => Some(Self::End),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub kind: MarkerKind,
    pub metadata: u32,
    pub data: Vec<u8>,
}

impl Marker {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u8(self.kind.code());
        writer.u32(self.metadata);
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let code = reader.u8()?;
        let kind = MarkerKind::from_code(code).ok_or(Error::UnknownTag {
            kind: "direct3d marker kind",
            value: u32::from(code),
        })?;
        let metadata = reader.u32()?;
        let data = reader.bytes()?;
        Ok(Self {
            kind,
            metadata,
            data,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileCoordinate {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub subresource: u32,
}

impl TileCoordinate {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.x);
        writer.u32(self.y);
        writer.u32(self.z);
        writer.u32(self.subresource);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            x: reader.u32()?,
            y: reader.u32()?,
            z: reader.u32()?,
            subresource: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRegionSize {
    pub num_tiles: u32,
    pub use_box: bool,
    pub width: u32,
    pub height: u16,
    pub depth: u16,
}

impl TileRegionSize {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.num_tiles);
        writer.bool(self.use_box);
        writer.u32(self.width);
        writer.u16(self.height);
        writer.u16(self.depth);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            num_tiles: reader.u32()?,
            use_box: reader.bool()?,
            width: reader.u32()?,
            height: reader.u16()?,
            depth: reader.u16()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRegion {
    pub start: TileCoordinate,
    pub size: TileRegionSize,
}

impl TileRegion {
    fn encode(self, writer: &mut Writer) {
        self.start.encode(writer);
        self.size.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            start: TileCoordinate::decode(reader)?,
            size: TileRegionSize::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRange {
    pub flags: u32,
    pub heap_start_offset: u32,
    pub tile_count: u32,
}

impl TileRange {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.flags);
        writer.u32(self.heap_start_offset);
        writer.u32(self.tile_count);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            heap_start_offset: reader.u32()?,
            tile_count: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileMappingUpdate {
    pub resource: ObjectId,
    pub regions: Vec<TileRegion>,
    pub heap: Option<ObjectId>,
    pub ranges: Vec<TileRange>,
    pub flags: u32,
    pub whole_resource: bool,
}

impl TileMappingUpdate {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.resource.raw());
        put_tile_regions(writer, &self.regions)?;
        put_option_object(writer, self.heap);
        writer.count(self.ranges.len())?;
        for range in &self.ranges {
            range.encode(writer);
        }
        writer.u32(self.flags);
        writer.bool(self.whole_resource);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let resource = ObjectId::from_raw(reader.u32()?);
        let regions = get_tile_regions(reader)?;
        let heap = get_option_object(reader)?;
        let count = reader.count()?;
        let mut ranges = Vec::with_capacity(count.min(1 << 20));
        for _ in 0..count {
            ranges.push(TileRange::decode(reader)?);
        }
        let flags = reader.u32()?;
        let whole_resource = reader.bool()?;
        Ok(Self {
            resource,
            regions,
            heap,
            ranges,
            flags,
            whole_resource,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileMappingCopy {
    pub destination: ObjectId,
    pub destination_coordinate: TileCoordinate,
    pub source: ObjectId,
    pub source_coordinate: TileCoordinate,
    pub region_size: TileRegionSize,
    pub flags: u32,
}

impl TileMappingCopy {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.destination.raw());
        self.destination_coordinate.encode(writer);
        writer.u32(self.source.raw());
        self.source_coordinate.encode(writer);
        self.region_size.encode(writer);
        writer.u32(self.flags);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: ObjectId::from_raw(reader.u32()?),
            destination_coordinate: TileCoordinate::decode(reader)?,
            source: ObjectId::from_raw(reader.u32()?),
            source_coordinate: TileCoordinate::decode(reader)?,
            region_size: TileRegionSize::decode(reader)?,
            flags: reader.u32()?,
        })
    }
}

pub fn put_tile_regions(writer: &mut Writer, regions: &[TileRegion]) -> Result<()> {
    writer.count(regions.len())?;
    for region in regions {
        region.encode(writer);
    }
    Ok(())
}

pub fn get_tile_regions(reader: &mut Reader<'_>) -> Result<Vec<TileRegion>> {
    let count = reader.count()?;
    let mut regions = Vec::with_capacity(count.min(1 << 20));
    for _ in 0..count {
        regions.push(TileRegion::decode(reader)?);
    }
    Ok(regions)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileMappingOperation {
    Update(TileMappingUpdate),
    Copy(TileMappingCopy),
}

impl TileMappingOperation {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Update(update) => {
                writer.u8(0);
                update.encode(writer)?;
            }
            Self::Copy(copy) => {
                writer.u8(1);
                copy.encode(writer);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Update(TileMappingUpdate::decode(reader)?)),
            1 => Ok(Self::Copy(TileMappingCopy::decode(reader)?)),
            value => Err(Error::UnknownTag {
                kind: "direct3d tile mapping operation",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Submission {
    Execute {
        queue: ObjectId,
        batch: Option<u32>,
        commands: Vec<Command>,
    },
    Signal {
        queue: ObjectId,
        fence: ObjectId,
        value: u64,
    },
    Wait {
        queue: ObjectId,
        fence: ObjectId,
        value: u64,
    },
    Marker {
        queue: ObjectId,
        marker: Marker,
    },
    UpdateTileMappings {
        queue: ObjectId,
        update: TileMappingUpdate,
    },
    CopyTileMappings {
        queue: ObjectId,
        copy: TileMappingCopy,
    },
    HostWrite {
        resource: ObjectId,
        offset: u64,
        data: Vec<u8>,
    },
    HostTextureWrite {
        resource: ObjectId,
        subresource: u32,
        destination_box: Option<Box3D>,
        row_pitch: u32,
        depth_pitch: u32,
        data: Vec<u8>,
    },
    VideoEncoderCpuResolve {
        encoder: ObjectId,
        input: crate::d3d12::VideoEncoderCpuResolveInput,
        output: crate::d3d12::VideoEncoderCpuResolveOutput,
    },
    VideoDeviceExecuteExtensionCommand {
        extension_command: ObjectId,
        parameters: crate::d3d12::VideoParameterPayload,
        output: crate::d3d12::VideoParameterPayload,
    },
}

impl Submission {
    pub fn queue(&self) -> ObjectId {
        match self {
            Self::Execute { queue, .. }
            | Self::Signal { queue, .. }
            | Self::Wait { queue, .. }
            | Self::Marker { queue, .. }
            | Self::UpdateTileMappings { queue, .. }
            | Self::CopyTileMappings { queue, .. } => *queue,
            Self::HostWrite { .. }
            | Self::HostTextureWrite { .. }
            | Self::VideoEncoderCpuResolve { .. }
            | Self::VideoDeviceExecuteExtensionCommand { .. } => ObjectId::NONE,
        }
    }

    pub fn commands(&self) -> &[Command] {
        match self {
            Self::Execute { commands, .. } => commands,
            _ => &[],
        }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Execute {
                queue,
                batch,
                commands,
            } => {
                writer.u8(0);
                writer.u32(queue.raw());
                match batch {
                    Some(batch) => {
                        writer.bool(true);
                        writer.u32(*batch);
                    }
                    None => writer.bool(false),
                }
                writer.count(commands.len())?;
                for command in commands {
                    command.encode(writer)?;
                }
            }
            Self::Signal {
                queue,
                fence,
                value,
            } => {
                writer.u8(1);
                writer.u32(queue.raw());
                writer.u32(fence.raw());
                writer.u64(*value);
            }
            Self::Wait {
                queue,
                fence,
                value,
            } => {
                writer.u8(2);
                writer.u32(queue.raw());
                writer.u32(fence.raw());
                writer.u64(*value);
            }
            Self::Marker { queue, marker } => {
                writer.u8(3);
                writer.u32(queue.raw());
                marker.encode(writer)?;
            }
            Self::UpdateTileMappings { queue, update } => {
                writer.u8(4);
                writer.u32(queue.raw());
                update.encode(writer)?;
            }
            Self::CopyTileMappings { queue, copy } => {
                writer.u8(5);
                writer.u32(queue.raw());
                copy.encode(writer);
            }
            Self::HostWrite {
                resource,
                offset,
                data,
            } => {
                writer.u8(6);
                writer.u32(resource.raw());
                writer.u64(*offset);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::VideoEncoderCpuResolve {
                encoder,
                input,
                output,
            } => {
                writer.u8(7);
                writer.u32(encoder.raw());
                crate::d3d12::video::encode_cpu_resolve_input(input, writer);
                crate::d3d12::video::encode_cpu_resolve_output(output, writer)?;
            }
            Self::VideoDeviceExecuteExtensionCommand {
                extension_command,
                parameters,
                output,
            } => {
                writer.u8(8);
                writer.u32(extension_command.raw());
                parameters.encode(writer)?;
                output.encode(writer)?;
            }
            Self::HostTextureWrite {
                resource,
                subresource,
                destination_box,
                row_pitch,
                depth_pitch,
                data,
            } => {
                writer.u8(9);
                writer.u32(resource.raw());
                writer.u32(*subresource);
                match destination_box {
                    Some(bounds) => {
                        writer.bool(true);
                        bounds.encode(writer);
                    }
                    None => writer.bool(false),
                }
                writer.u32(*row_pitch);
                writer.u32(*depth_pitch);
                writer.count(data.len())?;
                writer.bytes(data);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        if tag == 0 {
            let queue = ObjectId::from_raw(reader.u32()?);
            let batch = if reader.bool()? {
                Some(reader.u32()?)
            } else {
                None
            };
            let count = reader.count()?;
            let mut commands = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                commands.push(Command::decode(reader)?);
            }
            Ok(Self::Execute {
                queue,
                batch,
                commands,
            })
        } else if tag == 1 {
            Ok(Self::Signal {
                queue: ObjectId::from_raw(reader.u32()?),
                fence: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            })
        } else if tag == 2 {
            Ok(Self::Wait {
                queue: ObjectId::from_raw(reader.u32()?),
                fence: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            })
        } else if tag == 3 {
            Ok(Self::Marker {
                queue: ObjectId::from_raw(reader.u32()?),
                marker: Marker::decode(reader)?,
            })
        } else if tag == 4 {
            Ok(Self::UpdateTileMappings {
                queue: ObjectId::from_raw(reader.u32()?),
                update: TileMappingUpdate::decode(reader)?,
            })
        } else if tag == 5 {
            Ok(Self::CopyTileMappings {
                queue: ObjectId::from_raw(reader.u32()?),
                copy: TileMappingCopy::decode(reader)?,
            })
        } else if tag == 6 {
            Ok(Self::HostWrite {
                resource: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                data: reader.bytes()?,
            })
        } else if tag == 7 {
            let encoder = ObjectId::from_raw(reader.u32()?);
            let input = crate::d3d12::video::decode_cpu_resolve_input(reader)?;
            let output = crate::d3d12::video::decode_cpu_resolve_output(reader)?;
            Ok(Self::VideoEncoderCpuResolve {
                encoder,
                input,
                output,
            })
        } else if tag == 8 {
            let extension_command = ObjectId::from_raw(reader.u32()?);
            let parameters = crate::d3d12::VideoParameterPayload::decode(reader)?;
            let output = crate::d3d12::VideoParameterPayload::decode(reader)?;
            Ok(Self::VideoDeviceExecuteExtensionCommand {
                extension_command,
                parameters,
                output,
            })
        } else if tag == 9 {
            let resource = ObjectId::from_raw(reader.u32()?);
            let subresource = reader.u32()?;
            let destination_box = if reader.bool()? {
                Some(crate::direct3d::Box3D::decode(reader)?)
            } else {
                None
            };
            let row_pitch = reader.u32()?;
            let depth_pitch = reader.u32()?;
            let data = reader.bytes()?;
            Ok(Self::HostTextureWrite {
                resource,
                subresource,
                destination_box,
                row_pitch,
                depth_pitch,
                data,
            })
        } else {
            Err(Error::UnknownTag {
                kind: "direct3d submission",
                value: u32::from(tag),
            })
        }
    }
}
