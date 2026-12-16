use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_image::{Channel, ImageAspect, PixelFormat, Role};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StructureKey {
    pub id: ObjectId,
    pub offset: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructureKind {
    TopLevel,
    MidLevel,
    BottomLevel,
}

impl StructureKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::TopLevel => "top",
            Self::MidLevel => "mid",
            Self::BottomLevel => "bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferSlice {
    pub buffer: ObjectId,
    pub offset: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferStride {
    pub buffer: ObjectId,
    pub offset: u64,
    pub stride: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexFormat {
    U8,
    U16,
    U32,
}

impl IndexFormat {
    pub const fn bytes(self) -> u32 {
        match self {
            Self::U8 => 1,
            Self::U16 => 2,
            Self::U32 => 4,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::U8 => "U8_UINT",
            Self::U16 => "U16_UINT",
            Self::U32 => "U32_UINT",
        }
    }

    fn value(self, data: &[u8]) -> u32 {
        match self {
            Self::U8 => u32::from(data[0]),
            Self::U16 => u32::from(u16::from_le_bytes([data[0], data[1]])),
            Self::U32 => u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexBuffer {
    pub slice: BufferSlice,
    pub format: IndexFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriangleGeometryInput {
    pub flags: u32,
    pub vertex: Option<BufferStride>,
    pub vertex_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub transform: Option<BufferSlice>,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub transform_offset: u32,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AabbGeometryInput {
    pub flags: u32,
    pub aabbs: Option<BufferStride>,
    pub primitive_count: u64,
    pub primitive_offset: u32,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeometryInput {
    Triangles(TriangleGeometryInput),
    Aabbs(AabbGeometryInput),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstancesInput {
    pub data: BufferSlice,
    pub count: u32,
    pub primitive_offset: u32,
    pub array_of_pointers: bool,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructureInput {
    pub event: u32,
    pub key: StructureKey,
    pub kind: StructureKind,
    pub flags: u32,
    pub geometries: Vec<GeometryInput>,
    pub instances: Option<InstancesInput>,
    pub source: Option<StructureKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressRange {
    pub base: u64,
    pub size: u64,
    pub resource: ObjectId,
}

impl AddressRange {
    fn contains(self, address: u64) -> bool {
        address >= self.base && address - self.base < self.size
    }
}

pub trait Contents {
    fn buffer(&self, buffer: ObjectId) -> Option<&[u8]>;
}

impl Contents for BTreeMap<ObjectId, Vec<u8>> {
    fn buffer(&self, buffer: ObjectId) -> Option<&[u8]> {
        self.get(&buffer).map(Vec::as_slice)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub frame: u32,
    pub structures: Vec<StructureInput>,
    pub address_space: Vec<AddressRange>,
    pub references: BTreeMap<u64, StructureKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Triangle {
    pub vertices: [[f32; 3]; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Triangles {
    pub flags: u32,
    pub vertex: Option<BufferStride>,
    pub vertex_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub transform: Option<BufferSlice>,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub transform_offset: u32,
    pub indirect: bool,
    pub triangles: Vec<Triangle>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Aabbs {
    pub flags: u32,
    pub aabbs: Option<BufferStride>,
    pub primitive_count: u64,
    pub primitive_offset: u32,
    pub indirect: bool,
    pub bounds: Vec<Aabb>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Triangles(Triangles),
    Aabbs(Aabbs),
}

impl Geometry {
    pub const fn primitive_count(&self) -> u64 {
        match self {
            Self::Triangles(triangles) => triangles.primitive_count as u64,
            Self::Aabbs(aabbs) => aabbs.primitive_count,
        }
    }

    pub fn triangles(&self) -> &[Triangle] {
        match self {
            Self::Triangles(triangles) => &triangles.triangles,
            Self::Aabbs(_) => &[],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub transform: [[f32; 4]; 3],
    pub custom_index: u32,
    pub mask: u8,
    pub sbt_offset: u32,
    pub flags: u8,
    pub reference: u64,
    pub structure: Option<StructureKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Structure {
    pub event: u32,
    pub key: StructureKey,
    pub kind: StructureKind,
    pub flags: u32,
    pub geometries: Vec<Geometry>,
    pub instances: Vec<Instance>,
    pub source: Option<StructureKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub frame: u32,
    pub structures: Vec<Structure>,
}

impl Scene {
    pub fn structure(&self, key: StructureKey) -> Option<&Structure> {
        self.structures
            .iter()
            .rev()
            .find(|structure| structure.key == key)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("the capture holds no content for buffer {buffer}")]
    MissingBufferContent { buffer: ObjectId },
    #[error(
        "buffer {buffer} is {len} bytes but acceleration decoding reads {size} bytes at offset {offset}"
    )]
    BufferOverrun {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        len: u64,
    },
    #[error("acceleration structure offset or size arithmetic overflows")]
    OffsetOverflow,
    #[error(
        "acceleration structure {id}@{offset} declares {geometries} geometries but {ranges} build ranges"
    )]
    GeometryRangeCount {
        id: ObjectId,
        offset: u64,
        geometries: usize,
        ranges: usize,
    },
    #[error("triangle geometry vertex format {format} cannot decode triangle positions")]
    UnsupportedVertexFormat { format: &'static str },
    #[error("triangle geometry vertex format code 0x{format:x} cannot decode triangle positions")]
    UnknownVertexFormat { format: u32 },
    #[error("triangle geometry index format code 0x{format:x} is not supported")]
    UnsupportedIndexFormat { format: u32 },
    #[error("geometry stride {stride} is shorter than the {size}-byte element")]
    ShortStride { stride: u64, size: u64 },
    #[error("acceleration structure {id}@{offset} geometry {geometry} has no vertex buffer")]
    MissingVertexBuffer {
        id: ObjectId,
        offset: u64,
        geometry: usize,
    },
    #[error("acceleration structure {id}@{offset} geometry {geometry} has no AABB buffer")]
    MissingAabbBuffer {
        id: ObjectId,
        offset: u64,
        geometry: usize,
    },
    #[error("acceleration structure {id}@{offset} geometry {geometry} has no index buffer")]
    MissingIndexBuffer {
        id: ObjectId,
        offset: u64,
        geometry: usize,
    },
    #[error("top-level acceleration structure {id}@{offset} has no instance buffer")]
    MissingInstanceBuffer { id: ObjectId, offset: u64 },
    #[error("instance pointer 0x{address:x} resolves to no captured buffer")]
    UnresolvedPointer { address: u64 },
}

impl Input {
    pub fn decode(&self, contents: &impl Contents) -> Result<Scene, Error> {
        let mut address_space = self.address_space.clone();
        address_space.sort_by_key(|range| range.base);
        let decoder = Decoder {
            contents,
            address_space: &address_space,
            references: &self.references,
        };
        let mut structures = Vec::with_capacity(self.structures.len());
        for input in &self.structures {
            structures.push(decoder.structure(input)?);
        }
        Ok(Scene {
            frame: self.frame,
            structures,
        })
    }
}

struct PositionFormat {
    channels: &'static [Channel],
    bytes: u32,
}

fn slot(role: Role) -> Option<usize> {
    match role {
        Role::Red => Some(0),
        Role::Green => Some(1),
        Role::Blue => Some(2),
        Role::Alpha | Role::X | Role::Depth | Role::Stencil => None,
    }
}

fn position_format(format: PixelFormat) -> Result<PositionFormat, Error> {
    let channels =
        format
            .aspect_channels(ImageAspect::Color)
            .ok_or(Error::UnsupportedVertexFormat {
                format: format.bare_name(),
            })?;
    let mut present = [false; 3];
    let mut bytes = 0u32;
    for channel in channels {
        let Some(slot) = slot(channel.role) else {
            continue;
        };
        present[slot] = true;
        let end = (u32::from(channel.offset) + u32::from(channel.bits)).div_ceil(8);
        bytes = bytes.max(end);
    }
    if !present[0] || !present[1] {
        return Err(Error::UnsupportedVertexFormat {
            format: format.bare_name(),
        });
    }
    Ok(PositionFormat { channels, bytes })
}

fn decode_position(format: &PositionFormat, bytes: &[u8]) -> [f32; 3] {
    let mut position = [0f32; 3];
    for channel in format.channels {
        if let Some(slot) = slot(channel.role) {
            position[slot] = channel.value(bytes) as f32;
        }
    }
    position
}

fn float(data: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn transform3x4(data: &[u8]) -> [[f32; 4]; 3] {
    let mut matrix = [[0f32; 4]; 3];
    for (row, values) in matrix.iter_mut().enumerate() {
        for (column, value) in values.iter_mut().enumerate() {
            *value = float(data, (row * 4 + column) * 4);
        }
    }
    matrix
}

fn apply_transform(matrix: &[[f32; 4]; 3], point: [f32; 3]) -> [f32; 3] {
    let x = f64::from(point[0]);
    let y = f64::from(point[1]);
    let z = f64::from(point[2]);
    let apply = |row: [f32; 4]| {
        (f64::from(row[0]) * x + f64::from(row[1]) * y + f64::from(row[2]) * z + f64::from(row[3]))
            as f32
    };
    [apply(matrix[0]), apply(matrix[1]), apply(matrix[2])]
}

struct Decoder<'a, C: Contents> {
    contents: &'a C,
    address_space: &'a [AddressRange],
    references: &'a BTreeMap<u64, StructureKey>,
}

impl<C: Contents> Decoder<'_, C> {
    fn region(&self, buffer: ObjectId, offset: u64, size: u64) -> Result<&[u8], Error> {
        let data = self
            .contents
            .buffer(buffer)
            .ok_or(Error::MissingBufferContent { buffer })?;
        let end = offset.checked_add(size).ok_or(Error::OffsetOverflow)?;
        let len = data.len() as u64;
        if end > len {
            return Err(Error::BufferOverrun {
                buffer,
                offset,
                size,
                len,
            });
        }
        Ok(&data[offset as usize..end as usize])
    }

    fn address_range(&self, address: u64) -> Option<AddressRange> {
        let index = self
            .address_space
            .partition_point(|range| range.base <= address);
        let range = *self.address_space.get(index.checked_sub(1)?)?;
        range.contains(address).then_some(range)
    }

    fn resolve_reference(&self, reference: u64) -> Option<StructureKey> {
        if reference == 0 {
            return None;
        }
        if let Some(key) = self.references.get(&reference) {
            return Some(*key);
        }
        let range = self.address_range(reference)?;
        Some(StructureKey {
            id: range.resource,
            offset: reference - range.base,
        })
    }

    fn resolve_pointer(&self, pointer: u64) -> Result<(ObjectId, u64), Error> {
        let range = self
            .address_range(pointer)
            .ok_or(Error::UnresolvedPointer { address: pointer })?;
        Ok((range.resource, pointer - range.base))
    }

    fn structure(&self, input: &StructureInput) -> Result<Structure, Error> {
        let mut geometries = Vec::new();
        let mut instances = Vec::new();
        match input.kind {
            StructureKind::TopLevel | StructureKind::MidLevel => {
                let source = input
                    .instances
                    .as_ref()
                    .ok_or(Error::MissingInstanceBuffer {
                        id: input.key.id,
                        offset: input.key.offset,
                    })?;
                instances = self.instances(source)?;
            }
            StructureKind::BottomLevel => {
                for (index, geometry) in input.geometries.iter().enumerate() {
                    geometries.push(self.geometry(input.key, index, geometry)?);
                }
            }
        }
        Ok(Structure {
            event: input.event,
            key: input.key,
            kind: input.kind,
            flags: input.flags,
            geometries,
            instances,
            source: input.source,
        })
    }

    fn geometry(
        &self,
        key: StructureKey,
        index: usize,
        geometry: &GeometryInput,
    ) -> Result<Geometry, Error> {
        match geometry {
            GeometryInput::Triangles(input) => {
                Ok(Geometry::Triangles(self.triangles(key, index, input)?))
            }
            GeometryInput::Aabbs(input) => Ok(Geometry::Aabbs(self.aabbs(key, index, input)?)),
        }
    }

    fn triangles(
        &self,
        key: StructureKey,
        index: usize,
        input: &TriangleGeometryInput,
    ) -> Result<Triangles, Error> {
        let format = position_format(input.vertex_format)?;
        let mut triangles = Vec::new();
        if input.primitive_count > 0 {
            let vertex = input.vertex.ok_or(Error::MissingVertexBuffer {
                id: key.id,
                offset: key.offset,
                geometry: index,
            })?;
            if vertex.stride < u64::from(format.bytes) {
                return Err(Error::ShortStride {
                    stride: vertex.stride,
                    size: u64::from(format.bytes),
                });
            }
            let matrix = match input.transform {
                Some(slice) => {
                    let offset = slice
                        .offset
                        .checked_add(u64::from(input.transform_offset))
                        .ok_or(Error::OffsetOverflow)?;
                    let bytes = self.region(slice.buffer, offset, 48)?;
                    Some(transform3x4(bytes))
                }
                None => None,
            };
            let indices = match &input.index {
                Some(index) => {
                    let count = u64::from(input.primitive_count)
                        .checked_mul(3)
                        .ok_or(Error::OffsetOverflow)?;
                    let size = count
                        .checked_mul(u64::from(index.format.bytes()))
                        .ok_or(Error::OffsetOverflow)?;
                    let offset = index
                        .slice
                        .offset
                        .checked_add(u64::from(input.primitive_offset))
                        .ok_or(Error::OffsetOverflow)?;
                    let bytes = self.region(index.slice.buffer, offset, size)?;
                    let width = index.format.bytes() as usize;
                    let mut values = Vec::with_capacity(count as usize);
                    for position in 0..count as usize {
                        values.push(
                            index
                                .format
                                .value(&bytes[position * width..(position + 1) * width]),
                        );
                    }
                    Some(values)
                }
                None => None,
            };
            for primitive in 0..input.primitive_count {
                let local = if let Some(indices) = &indices {
                    let base = primitive as usize * 3;
                    let mut vertices = [[0f32; 3]; 3];
                    for (corner, slot) in vertices.iter_mut().enumerate() {
                        let raw = u64::from(indices[base + corner])
                            .checked_add(u64::from(input.first_vertex))
                            .ok_or(Error::OffsetOverflow)?;
                        let offset = vertex
                            .offset
                            .checked_add(
                                raw.checked_mul(vertex.stride)
                                    .ok_or(Error::OffsetOverflow)?,
                            )
                            .ok_or(Error::OffsetOverflow)?;
                        *slot = self.position(vertex.buffer, offset, &format)?;
                    }
                    vertices
                } else {
                    let first = vertex
                        .offset
                        .checked_add(u64::from(input.primitive_offset))
                        .ok_or(Error::OffsetOverflow)?
                        .checked_add(
                            vertex
                                .stride
                                .checked_mul(u64::from(input.first_vertex))
                                .ok_or(Error::OffsetOverflow)?,
                        )
                        .ok_or(Error::OffsetOverflow)?;
                    let step = u64::from(primitive)
                        .checked_mul(3)
                        .and_then(|value| value.checked_mul(vertex.stride))
                        .ok_or(Error::OffsetOverflow)?;
                    let first = first.checked_add(step).ok_or(Error::OffsetOverflow)?;
                    let mut vertices = [[0f32; 3]; 3];
                    for (corner, slot) in vertices.iter_mut().enumerate() {
                        let offset = first
                            .checked_add(
                                u64::try_from(corner)
                                    .ok()
                                    .and_then(|value| value.checked_mul(vertex.stride))
                                    .ok_or(Error::OffsetOverflow)?,
                            )
                            .ok_or(Error::OffsetOverflow)?;
                        *slot = self.position(vertex.buffer, offset, &format)?;
                    }
                    vertices
                };
                let vertices = match &matrix {
                    Some(matrix) => local.map(|point| apply_transform(matrix, point)),
                    None => local,
                };
                triangles.push(Triangle { vertices });
            }
        }
        Ok(Triangles {
            flags: input.flags,
            vertex: input.vertex,
            vertex_format: input.vertex_format,
            index: input.index,
            transform: input.transform,
            primitive_count: input.primitive_count,
            primitive_offset: input.primitive_offset,
            first_vertex: input.first_vertex,
            transform_offset: input.transform_offset,
            indirect: input.indirect,
            triangles,
        })
    }

    fn position(
        &self,
        buffer: ObjectId,
        offset: u64,
        format: &PositionFormat,
    ) -> Result<[f32; 3], Error> {
        let bytes = self.region(buffer, offset, u64::from(format.bytes))?;
        Ok(decode_position(format, bytes))
    }

    fn aabbs(
        &self,
        key: StructureKey,
        index: usize,
        input: &AabbGeometryInput,
    ) -> Result<Aabbs, Error> {
        let mut bounds = Vec::new();
        if input.primitive_count > 0 {
            let aabbs = input.aabbs.ok_or(Error::MissingAabbBuffer {
                id: key.id,
                offset: key.offset,
                geometry: index,
            })?;
            if aabbs.stride < 24 {
                return Err(Error::ShortStride {
                    stride: aabbs.stride,
                    size: 24,
                });
            }
            let base = aabbs
                .offset
                .checked_add(u64::from(input.primitive_offset))
                .ok_or(Error::OffsetOverflow)?;
            for primitive in 0..input.primitive_count {
                let offset = base
                    .checked_add(
                        primitive
                            .checked_mul(aabbs.stride)
                            .ok_or(Error::OffsetOverflow)?,
                    )
                    .ok_or(Error::OffsetOverflow)?;
                let bytes = self.region(aabbs.buffer, offset, 24)?;
                bounds.push(Aabb {
                    min: [float(bytes, 0), float(bytes, 4), float(bytes, 8)],
                    max: [float(bytes, 12), float(bytes, 16), float(bytes, 20)],
                });
            }
        }
        Ok(Aabbs {
            flags: input.flags,
            aabbs: input.aabbs,
            primitive_count: input.primitive_count,
            primitive_offset: input.primitive_offset,
            indirect: input.indirect,
            bounds,
        })
    }

    fn instances(&self, source: &InstancesInput) -> Result<Vec<Instance>, Error> {
        if source.count == 0 {
            return Ok(Vec::new());
        }
        let base = source
            .data
            .offset
            .checked_add(u64::from(source.primitive_offset))
            .ok_or(Error::OffsetOverflow)?;
        let mut instances = Vec::new();
        for index in 0..source.count {
            let (buffer, offset) = if source.array_of_pointers {
                let pointer_offset = base
                    .checked_add(
                        u64::from(index)
                            .checked_mul(8)
                            .ok_or(Error::OffsetOverflow)?,
                    )
                    .ok_or(Error::OffsetOverflow)?;
                let bytes = self.region(source.data.buffer, pointer_offset, 8)?;
                let pointer = u64::from_le_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
                ]);
                self.resolve_pointer(pointer)?
            } else {
                let offset = base
                    .checked_add(
                        u64::from(index)
                            .checked_mul(64)
                            .ok_or(Error::OffsetOverflow)?,
                    )
                    .ok_or(Error::OffsetOverflow)?;
                (source.data.buffer, offset)
            };
            let bytes = self.region(buffer, offset, 64)?;
            let word = u32::from_le_bytes([bytes[48], bytes[49], bytes[50], bytes[51]]);
            let word2 = u32::from_le_bytes([bytes[52], bytes[53], bytes[54], bytes[55]]);
            let reference = u64::from_le_bytes([
                bytes[56], bytes[57], bytes[58], bytes[59], bytes[60], bytes[61], bytes[62],
                bytes[63],
            ]);
            instances.push(Instance {
                transform: transform3x4(&bytes[..48]),
                custom_index: word & 0x00ff_ffff,
                mask: (word >> 24) as u8,
                sbt_offset: word2 & 0x00ff_ffff,
                flags: (word2 >> 24) as u8,
                reference,
                structure: self.resolve_reference(reference),
            });
        }
        Ok(instances)
    }
}
