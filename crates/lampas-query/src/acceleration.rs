use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_image::{Channel, ImageAspect, PixelFormat, Role};
use thiserror::Error;

pub fn dense_geometry_format_name(value: u32) -> &'static str {
    match value {
        lampas_model::vulkan::acceleration::COMPRESSED_TRIANGLE_FORMAT_DGF1_AMDX => "DGF1",
        _ => "UNKNOWN",
    }
}

pub fn lss_indexing_mode_name(value: u32) -> &'static str {
    match value {
        lampas_model::vulkan::acceleration::RAY_TRACING_LSS_INDEXING_MODE_LIST_NV => "LIST",
        lampas_model::vulkan::acceleration::RAY_TRACING_LSS_INDEXING_MODE_SUCCESSIVE_NV => {
            "SUCCESSIVE"
        }
        _ => "UNKNOWN",
    }
}

pub fn lss_end_caps_mode_name(value: u32) -> &'static str {
    match value {
        lampas_model::vulkan::acceleration::RAY_TRACING_LSS_PRIMITIVE_END_CAPS_MODE_NONE_NV => {
            "NONE"
        }
        lampas_model::vulkan::acceleration::RAY_TRACING_LSS_PRIMITIVE_END_CAPS_MODE_CHAINED_NV => {
            "CHAINED"
        }
        _ => "UNKNOWN",
    }
}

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
    OpacityMicromap,
    Cluster,
    ClusterTemplate,
    ClusterBottomLevel,
}

impl StructureKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::TopLevel => "top",
            Self::MidLevel => "mid",
            Self::BottomLevel => "bottom",
            Self::OpacityMicromap => "opacity-micromap",
            Self::Cluster => "cluster",
            Self::ClusterTemplate => "cluster-template",
            Self::ClusterBottomLevel => "cluster-bottom",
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
    pub stride: u64,
}

impl IndexBuffer {
    pub const fn tight(slice: BufferSlice, format: IndexFormat) -> Self {
        Self {
            slice,
            format,
            stride: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmmLinkage {
    pub index: Option<IndexBuffer>,
    pub index_format: u32,
    pub base_location: u32,
    pub array: Option<BufferSlice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformLayout {
    RowMajor,
    ColumnMajor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriangleGeometryInput {
    pub flags: u32,
    pub vertices: Vec<BufferStride>,
    pub vertex_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub transform: Option<BufferSlice>,
    pub transform_layout: TransformLayout,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub transform_offset: u32,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AabbGeometryInput {
    pub flags: u32,
    pub aabbs: Vec<BufferStride>,
    pub primitive_count: u64,
    pub primitive_offset: u32,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpheresGeometryInput {
    pub flags: u32,
    pub vertices: BufferStride,
    pub vertex_format: PixelFormat,
    pub radius: BufferStride,
    pub radius_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub index_stride: u64,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinearSweptSpheresGeometryInput {
    pub flags: u32,
    pub vertices: BufferStride,
    pub vertex_format: PixelFormat,
    pub radius: BufferStride,
    pub radius_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub index_stride: u64,
    pub indexing_mode: u32,
    pub end_caps_mode: u32,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DenseGeometryFormatTrianglesGeometryInput {
    pub flags: u32,
    pub compressed_data: BufferSlice,
    pub data_size: u64,
    pub num_triangles: u32,
    pub num_vertices: u32,
    pub max_primitive_index: u32,
    pub max_geometry_index: u32,
    pub format: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeometryInput {
    Triangles(TriangleGeometryInput),
    OmmTriangles {
        triangles: TriangleGeometryInput,
        omm: OmmLinkage,
    },
    Aabbs(AabbGeometryInput),
    Spheres(SpheresGeometryInput),
    LinearSweptSpheres(LinearSweptSpheresGeometryInput),
    DenseGeometryFormatTriangles(DenseGeometryFormatTrianglesGeometryInput),
    Unsupported {
        kind: &'static str,
        primitive_count: u64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum InstanceLayout {
    Vulkan,
    ArrayOfPointers,
    Explicit(Vec<ExplicitInstance>),
    Metal {
        descriptor_type: u32,
        stride: u64,
        transform_layout: TransformLayout,
        structures: Vec<ObjectId>,
        resource_structures: BTreeMap<u64, ObjectId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExplicitInstance {
    pub transform: [[f32; 4]; 3],
    pub custom_index: u32,
    pub mask: u32,
    pub sbt_offset: u32,
    pub flags: u32,
    pub reference: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionTransformLayout {
    PackedFloat4x3,
    Component,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionTransformsInput {
    pub buffer: Option<BufferSlice>,
    pub stride: u64,
    pub layout: MotionTransformLayout,
    pub count: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstancesInput {
    pub data: BufferSlice,
    pub count: u32,
    pub primitive_offset: u32,
    pub layout: InstanceLayout,
    pub motion: Option<MotionTransformsInput>,
    pub indirect: bool,
}

#[derive(Clone, Debug, PartialEq)]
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
    pub vertices: Vec<BufferStride>,
    pub vertex_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub transform: Option<BufferSlice>,
    pub transform_layout: TransformLayout,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub transform_offset: u32,
    pub indirect: bool,
    pub omm: Option<OmmLinkage>,
    pub keyframes: Vec<Vec<Triangle>>,
}

impl Triangles {
    pub fn triangles(&self) -> &[Triangle] {
        self.keyframes.first().map(Vec::as_slice).unwrap_or(&[])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Aabbs {
    pub flags: u32,
    pub aabbs: Vec<BufferStride>,
    pub primitive_count: u64,
    pub primitive_offset: u32,
    pub indirect: bool,
    pub keyframes: Vec<Vec<Aabb>>,
}

impl Aabbs {
    pub fn bounds(&self) -> &[Aabb] {
        self.keyframes.first().map(Vec::as_slice).unwrap_or(&[])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sphere {
    pub center: [f32; 3],
    pub radius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spheres {
    pub flags: u32,
    pub vertices: BufferStride,
    pub vertex_format: PixelFormat,
    pub radius: BufferStride,
    pub radius_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub index_stride: u64,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub indirect: bool,
    pub keyframes: Vec<Vec<Sphere>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinearSweptSphere {
    pub vertices: [[f32; 3]; 2],
    pub radii: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinearSweptSpheres {
    pub flags: u32,
    pub vertices: BufferStride,
    pub vertex_format: PixelFormat,
    pub radius: BufferStride,
    pub radius_format: PixelFormat,
    pub index: Option<IndexBuffer>,
    pub index_stride: u64,
    pub indexing_mode: u32,
    pub end_caps_mode: u32,
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub indirect: bool,
    pub keyframes: Vec<Vec<LinearSweptSphere>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DenseGeometryFormatTriangles {
    pub flags: u32,
    pub compressed_data: BufferSlice,
    pub data_size: u64,
    pub num_triangles: u32,
    pub num_vertices: u32,
    pub max_primitive_index: u32,
    pub max_geometry_index: u32,
    pub format: u32,
    pub keyframes: Vec<Vec<Triangle>>,
}

impl DenseGeometryFormatTriangles {
    pub fn triangles(&self) -> &[Triangle] {
        self.keyframes.first().map(Vec::as_slice).unwrap_or(&[])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Triangles(Triangles),
    Aabbs(Aabbs),
    Spheres(Spheres),
    LinearSweptSpheres(LinearSweptSpheres),
    DenseGeometryFormatTriangles(DenseGeometryFormatTriangles),
    Unsupported {
        kind: &'static str,
        primitive_count: u64,
    },
}

impl Geometry {
    pub const fn primitive_count(&self) -> u64 {
        match self {
            Self::Triangles(triangles) => triangles.primitive_count as u64,
            Self::Aabbs(aabbs) => aabbs.primitive_count,
            Self::Spheres(spheres) => spheres.primitive_count as u64,
            Self::LinearSweptSpheres(spheres) => spheres.primitive_count as u64,
            Self::DenseGeometryFormatTriangles(triangles) => triangles.num_triangles as u64,
            Self::Unsupported {
                primitive_count, ..
            } => *primitive_count,
        }
    }

    pub fn triangles(&self) -> &[Triangle] {
        match self {
            Self::Triangles(triangles) => triangles.triangles(),
            Self::DenseGeometryFormatTriangles(triangles) => triangles.triangles(),
            Self::Aabbs(_)
            | Self::Spheres(_)
            | Self::LinearSweptSpheres(_)
            | Self::Unsupported { .. } => &[],
        }
    }

    pub fn triangle_keyframes(&self) -> &[Vec<Triangle>] {
        match self {
            Self::Triangles(triangles) => &triangles.keyframes,
            Self::DenseGeometryFormatTriangles(triangles) => &triangles.keyframes,
            Self::Aabbs(_)
            | Self::Spheres(_)
            | Self::LinearSweptSpheres(_)
            | Self::Unsupported { .. } => &[],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstanceMotion {
    pub transforms: Vec<[[f32; 4]; 3]>,
    pub start_border_mode: u32,
    pub end_border_mode: u32,
    pub start_time: f32,
    pub end_time: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub transform: [[f32; 4]; 3],
    pub custom_index: u32,
    pub mask: u32,
    pub sbt_offset: u32,
    pub flags: u32,
    pub reference: u64,
    pub structure: Option<StructureKey>,
    pub motion: Option<InstanceMotion>,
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
    #[error("radius format {format} cannot decode primitive radii")]
    UnsupportedRadiusFormat { format: &'static str },
    #[error("radius format code 0x{format:x} cannot decode primitive radii")]
    UnknownRadiusFormat { format: u32 },
    #[error("dense geometry format triangles decoding failed: {0}")]
    DenseGeometryFormat(#[from] crate::dense_geometry::Error),
    #[error(
        "acceleration structure {id}@{offset} geometry {geometry} has no compressed dense geometry data buffer"
    )]
    MissingDenseGeometryData {
        id: ObjectId,
        offset: u64,
        geometry: usize,
    },
    #[error("linear swept sphere indexing mode {mode} is not supported")]
    UnsupportedIndexingMode { mode: u32 },
    #[error("acceleration structure {id}@{offset} geometry {geometry} has no radius buffer")]
    MissingRadiusBuffer {
        id: ObjectId,
        offset: u64,
        geometry: usize,
    },
    #[error("triangle geometry index format code 0x{format:x} is not supported")]
    UnsupportedIndexFormat { format: u32 },
    #[error(
        "acceleration structure transformation matrix layout code 0x{layout:x} is not supported"
    )]
    UnsupportedTransformLayout { layout: u32 },
    #[error(
        "acceleration structure {kind} geometry with {primitives} primitive(s) cannot be decoded"
    )]
    UnsupportedGeometry { kind: &'static str, primitives: u64 },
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
    #[error("instance descriptor type {descriptor_type} is not supported")]
    UnsupportedInstanceDescriptorType { descriptor_type: u32 },
    #[error("motion transform type code 0x{layout:x} is not supported")]
    UnsupportedMotionTransformLayout { layout: u32 },
    #[error(
        "instance motion transforms [{start}..{end}) exceed the {count} motion transform(s) of acceleration structure {id}@{offset}"
    )]
    MotionTransformRange {
        id: ObjectId,
        offset: u64,
        start: u32,
        end: u64,
        count: u64,
    },
    #[error(
        "acceleration structure {id}@{offset} has motion instances but no motion transform buffer"
    )]
    MissingMotionTransformBuffer { id: ObjectId, offset: u64 },
    #[error("instance count {count} exceeds the descriptor's maximum {max}")]
    InstanceCountExceedsMax { count: u32, max: u64 },
    #[error("acceleration structure {id}@{offset} {message}")]
    InvalidStructure {
        id: ObjectId,
        offset: u64,
        message: String,
    },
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

struct RadiusFormat {
    channel: Channel,
    bytes: u32,
}

fn radius_format(format: PixelFormat) -> Result<RadiusFormat, Error> {
    let channels =
        format
            .aspect_channels(ImageAspect::Color)
            .ok_or(Error::UnsupportedRadiusFormat {
                format: format.bare_name(),
            })?;
    let channel = channels
        .iter()
        .copied()
        .find(|channel| channel.role == Role::Red)
        .ok_or(Error::UnsupportedRadiusFormat {
            format: format.bare_name(),
        })?;
    let bytes = channels
        .iter()
        .map(|channel| (u32::from(channel.offset) + u32::from(channel.bits)).div_ceil(8))
        .max()
        .unwrap_or(0);
    Ok(RadiusFormat { channel, bytes })
}

fn decode_radius(format: &RadiusFormat, bytes: &[u8]) -> f32 {
    format.channel.value(bytes) as f32
}

fn float(data: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn transform3x4(data: &[u8], layout: TransformLayout) -> [[f32; 4]; 3] {
    let mut matrix = [[0f32; 4]; 3];
    match layout {
        TransformLayout::RowMajor => {
            for (row, values) in matrix.iter_mut().enumerate() {
                for (column, value) in values.iter_mut().enumerate() {
                    *value = float(data, (row * 4 + column) * 4);
                }
            }
        }
        TransformLayout::ColumnMajor => {
            for column in 0..4 {
                for (row, values) in matrix.iter_mut().enumerate() {
                    values[column] = float(data, (column * 3 + row) * 4);
                }
            }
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
                instances = self.instances(input.key, source)?;
            }
            StructureKind::BottomLevel
            | StructureKind::Cluster
            | StructureKind::ClusterTemplate
            | StructureKind::ClusterBottomLevel => {
                for (index, geometry) in input.geometries.iter().enumerate() {
                    geometries.push(self.geometry(input.key, index, geometry)?);
                }
            }
            StructureKind::OpacityMicromap => {}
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
            GeometryInput::Triangles(input) => Ok(Geometry::Triangles(
                self.triangles(key, index, input, None)?,
            )),
            GeometryInput::OmmTriangles { triangles, omm } => Ok(Geometry::Triangles(
                self.triangles(key, index, triangles, Some(omm.clone()))?,
            )),
            GeometryInput::Aabbs(input) => Ok(Geometry::Aabbs(self.aabbs(key, index, input)?)),
            GeometryInput::Spheres(input) => {
                Ok(Geometry::Spheres(self.spheres(key, index, input)?))
            }
            GeometryInput::LinearSweptSpheres(input) => Ok(Geometry::LinearSweptSpheres(
                self.linear_swept_spheres(key, index, input)?,
            )),
            GeometryInput::DenseGeometryFormatTriangles(input) => {
                Ok(Geometry::DenseGeometryFormatTriangles(
                    self.dense_geometry_format_triangles(key, index, input)?,
                ))
            }
            GeometryInput::Unsupported {
                kind,
                primitive_count,
            } => Ok(Geometry::Unsupported {
                kind,
                primitive_count: *primitive_count,
            }),
        }
    }

    fn triangles(
        &self,
        key: StructureKey,
        index: usize,
        input: &TriangleGeometryInput,
        omm: Option<OmmLinkage>,
    ) -> Result<Triangles, Error> {
        let format = position_format(input.vertex_format)?;
        let mut keyframes = Vec::new();
        if input.primitive_count > 0 {
            if input.vertices.is_empty() {
                return Err(Error::MissingVertexBuffer {
                    id: key.id,
                    offset: key.offset,
                    geometry: index,
                });
            }
            for vertex in &input.vertices {
                if vertex.stride < u64::from(format.bytes) {
                    return Err(Error::ShortStride {
                        stride: vertex.stride,
                        size: u64::from(format.bytes),
                    });
                }
            }
            let matrix = match input.transform {
                Some(slice) => {
                    let offset = slice
                        .offset
                        .checked_add(u64::from(input.transform_offset))
                        .ok_or(Error::OffsetOverflow)?;
                    let bytes = self.region(slice.buffer, offset, 48)?;
                    Some(transform3x4(bytes, input.transform_layout))
                }
                None => None,
            };
            let indices = match &input.index {
                Some(index) => {
                    let count = u64::from(input.primitive_count)
                        .checked_mul(3)
                        .ok_or(Error::OffsetOverflow)?;
                    let width = u64::from(index.format.bytes());
                    let stride = if index.stride == 0 {
                        width
                    } else {
                        index.stride
                    };
                    if stride < width {
                        return Err(Error::ShortStride {
                            stride,
                            size: width,
                        });
                    }
                    let size = stride
                        .checked_mul(count - 1)
                        .and_then(|value| value.checked_add(width))
                        .ok_or(Error::OffsetOverflow)?;
                    let offset = index
                        .slice
                        .offset
                        .checked_add(u64::from(input.primitive_offset))
                        .ok_or(Error::OffsetOverflow)?;
                    let bytes = self.region(index.slice.buffer, offset, size)?;
                    let width = width as usize;
                    let stride = stride as usize;
                    let mut values = Vec::with_capacity(count as usize);
                    for position in 0..count as usize {
                        let start = position * stride;
                        values.push(index.format.value(&bytes[start..start + width]));
                    }
                    Some(values)
                }
                None => None,
            };
            for vertex in &input.vertices {
                let mut frame = Vec::with_capacity(input.primitive_count as usize);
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
                    frame.push(Triangle { vertices });
                }
                keyframes.push(frame);
            }
        }
        Ok(Triangles {
            flags: input.flags,
            vertices: input.vertices.clone(),
            vertex_format: input.vertex_format,
            index: input.index,
            transform: input.transform,
            transform_layout: input.transform_layout,
            primitive_count: input.primitive_count,
            primitive_offset: input.primitive_offset,
            first_vertex: input.first_vertex,
            transform_offset: input.transform_offset,
            indirect: input.indirect,
            omm,
            keyframes,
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
        let mut keyframes = Vec::new();
        if input.primitive_count > 0 {
            if input.aabbs.is_empty() {
                return Err(Error::MissingAabbBuffer {
                    id: key.id,
                    offset: key.offset,
                    geometry: index,
                });
            }
            for aabbs in &input.aabbs {
                if aabbs.stride < 24 {
                    return Err(Error::ShortStride {
                        stride: aabbs.stride,
                        size: 24,
                    });
                }
            }
            for aabbs in &input.aabbs {
                let mut bounds = Vec::with_capacity(input.primitive_count as usize);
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
                keyframes.push(bounds);
            }
        }
        Ok(Aabbs {
            flags: input.flags,
            aabbs: input.aabbs.clone(),
            primitive_count: input.primitive_count,
            primitive_offset: input.primitive_offset,
            indirect: input.indirect,
            keyframes,
        })
    }

    fn index_values(
        &self,
        index: &IndexBuffer,
        index_stride: u64,
        count: u64,
        primitive_offset: u32,
    ) -> Result<Vec<u32>, Error> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let width = u64::from(index.format.bytes());
        let stride = if index_stride == 0 {
            width
        } else {
            index_stride
        };
        if stride < width {
            return Err(Error::ShortStride {
                stride,
                size: width,
            });
        }
        let base = index
            .slice
            .offset
            .checked_add(u64::from(primitive_offset))
            .ok_or(Error::OffsetOverflow)?;
        let size = stride
            .checked_mul(count - 1)
            .and_then(|value| value.checked_add(width))
            .ok_or(Error::OffsetOverflow)?;
        let bytes = self.region(index.slice.buffer, base, size)?;
        let width = width as usize;
        let stride = stride as usize;
        let mut values = Vec::with_capacity(count as usize);
        for position in 0..count as usize {
            let start = position * stride;
            values.push(index.format.value(&bytes[start..start + width]));
        }
        Ok(values)
    }

    fn radius(&self, buffer: ObjectId, offset: u64, format: &RadiusFormat) -> Result<f32, Error> {
        let bytes = self.region(buffer, offset, u64::from(format.bytes))?;
        Ok(decode_radius(format, bytes))
    }

    fn spheres(
        &self,
        key: StructureKey,
        index: usize,
        input: &SpheresGeometryInput,
    ) -> Result<Spheres, Error> {
        let format = position_format(input.vertex_format)?;
        let radius_format = radius_format(input.radius_format)?;
        let mut keyframes = Vec::new();
        if input.primitive_count > 0 {
            if input.vertices.buffer.is_none() {
                return Err(Error::MissingVertexBuffer {
                    id: key.id,
                    offset: key.offset,
                    geometry: index,
                });
            }
            if input.radius.buffer.is_none() {
                return Err(Error::MissingRadiusBuffer {
                    id: key.id,
                    offset: key.offset,
                    geometry: index,
                });
            }
            if input.vertices.stride < u64::from(format.bytes) {
                return Err(Error::ShortStride {
                    stride: input.vertices.stride,
                    size: u64::from(format.bytes),
                });
            }
            if input.radius.stride < u64::from(radius_format.bytes) {
                return Err(Error::ShortStride {
                    stride: input.radius.stride,
                    size: u64::from(radius_format.bytes),
                });
            }
            let indices = match &input.index {
                Some(index_buffer) => {
                    if index_buffer.slice.buffer.is_none() {
                        return Err(Error::MissingIndexBuffer {
                            id: key.id,
                            offset: key.offset,
                            geometry: index,
                        });
                    }
                    let values = self.index_values(
                        index_buffer,
                        input.index_stride,
                        u64::from(input.primitive_count),
                        input.primitive_offset,
                    )?;
                    Some(
                        values
                            .into_iter()
                            .map(|value| {
                                u64::from(value).checked_add(u64::from(input.first_vertex))
                            })
                            .collect::<Option<Vec<_>>>()
                            .ok_or(Error::OffsetOverflow)?,
                    )
                }
                None => None,
            };
            let mut frame = Vec::with_capacity(input.primitive_count as usize);
            for primitive in 0..input.primitive_count {
                let (vertex_element, radius_element) = match &indices {
                    Some(values) => {
                        let element = values[primitive as usize];
                        (element, element)
                    }
                    None => {
                        let element = u64::from(input.first_vertex)
                            .checked_add(u64::from(primitive))
                            .ok_or(Error::OffsetOverflow)?;
                        (element, element)
                    }
                };
                let vertex_offset = match &indices {
                    Some(_) => input
                        .vertices
                        .offset
                        .checked_add(
                            vertex_element
                                .checked_mul(input.vertices.stride)
                                .ok_or(Error::OffsetOverflow)?,
                        )
                        .ok_or(Error::OffsetOverflow)?,
                    None => input
                        .vertices
                        .offset
                        .checked_add(u64::from(input.primitive_offset))
                        .and_then(|offset| {
                            vertex_element
                                .checked_mul(input.vertices.stride)
                                .and_then(|delta| offset.checked_add(delta))
                        })
                        .ok_or(Error::OffsetOverflow)?,
                };
                let radius_offset = match &indices {
                    Some(_) => input
                        .radius
                        .offset
                        .checked_add(
                            radius_element
                                .checked_mul(input.radius.stride)
                                .ok_or(Error::OffsetOverflow)?,
                        )
                        .ok_or(Error::OffsetOverflow)?,
                    None => input
                        .radius
                        .offset
                        .checked_add(u64::from(input.primitive_offset))
                        .and_then(|offset| {
                            radius_element
                                .checked_mul(input.radius.stride)
                                .and_then(|delta| offset.checked_add(delta))
                        })
                        .ok_or(Error::OffsetOverflow)?,
                };
                let center = self.position(input.vertices.buffer, vertex_offset, &format)?;
                let radius = self.radius(input.radius.buffer, radius_offset, &radius_format)?;
                frame.push(Sphere { center, radius });
            }
            keyframes.push(frame);
        }
        Ok(Spheres {
            flags: input.flags,
            vertices: input.vertices,
            vertex_format: input.vertex_format,
            radius: input.radius,
            radius_format: input.radius_format,
            index: input.index,
            index_stride: input.index_stride,
            primitive_count: input.primitive_count,
            primitive_offset: input.primitive_offset,
            first_vertex: input.first_vertex,
            indirect: input.indirect,
            keyframes,
        })
    }

    fn linear_swept_spheres(
        &self,
        key: StructureKey,
        index: usize,
        input: &LinearSweptSpheresGeometryInput,
    ) -> Result<LinearSweptSpheres, Error> {
        let format = position_format(input.vertex_format)?;
        let radius_format = radius_format(input.radius_format)?;
        let mut keyframes = Vec::new();
        if input.primitive_count > 0 {
            if input.vertices.buffer.is_none() {
                return Err(Error::MissingVertexBuffer {
                    id: key.id,
                    offset: key.offset,
                    geometry: index,
                });
            }
            if input.radius.buffer.is_none() {
                return Err(Error::MissingRadiusBuffer {
                    id: key.id,
                    offset: key.offset,
                    geometry: index,
                });
            }
            if input.vertices.stride < u64::from(format.bytes) {
                return Err(Error::ShortStride {
                    stride: input.vertices.stride,
                    size: u64::from(format.bytes),
                });
            }
            if input.radius.stride < u64::from(radius_format.bytes) {
                return Err(Error::ShortStride {
                    stride: input.radius.stride,
                    size: u64::from(radius_format.bytes),
                });
            }
            let indexed = input.index.is_some();
            let pairs = match &input.index {
                Some(index_buffer) => {
                    if index_buffer.slice.buffer.is_none() {
                        return Err(Error::MissingIndexBuffer {
                            id: key.id,
                            offset: key.offset,
                            geometry: index,
                        });
                    }
                    match input.indexing_mode {
                        lampas_model::vulkan::acceleration::RAY_TRACING_LSS_INDEXING_MODE_LIST_NV => {
                            let count = u64::from(input.primitive_count)
                                .checked_mul(2)
                                .ok_or(Error::OffsetOverflow)?;
                            let values = self.index_values(
                                index_buffer,
                                input.index_stride,
                                count,
                                input.primitive_offset,
                            )?;
                            let mut pairs = Vec::with_capacity(input.primitive_count as usize);
                            for pair in values.as_chunks::<2>().0 {
                                let start = u64::from(pair[0])
                                    .checked_add(u64::from(input.first_vertex))
                                    .ok_or(Error::OffsetOverflow)?;
                                let end = u64::from(pair[1])
                                    .checked_add(u64::from(input.first_vertex))
                                    .ok_or(Error::OffsetOverflow)?;
                                pairs.push((start, end));
                            }
                            pairs
                        }
                        lampas_model::vulkan::acceleration::RAY_TRACING_LSS_INDEXING_MODE_SUCCESSIVE_NV => {
                            let values = self.index_values(
                                index_buffer,
                                input.index_stride,
                                u64::from(input.primitive_count),
                                input.primitive_offset,
                            )?;
                            let mut pairs = Vec::with_capacity(values.len());
                            for value in values {
                                let start = u64::from(value)
                                    .checked_add(u64::from(input.first_vertex))
                                    .ok_or(Error::OffsetOverflow)?;
                                let end = start.checked_add(1).ok_or(Error::OffsetOverflow)?;
                                pairs.push((start, end));
                            }
                            pairs
                        }
                        mode => return Err(Error::UnsupportedIndexingMode { mode }),
                    }
                }
                None => {
                    if input.indexing_mode
                        == lampas_model::vulkan::acceleration::RAY_TRACING_LSS_INDEXING_MODE_SUCCESSIVE_NV
                    {
                        return Err(Error::MissingIndexBuffer {
                            id: key.id,
                            offset: key.offset,
                            geometry: index,
                        });
                    }
                    let mut pairs = Vec::with_capacity(input.primitive_count as usize);
                    for primitive in 0..u64::from(input.primitive_count) {
                        let start = u64::from(input.first_vertex)
                            .checked_add(primitive.checked_mul(2).ok_or(Error::OffsetOverflow)?)
                            .ok_or(Error::OffsetOverflow)?;
                        let end = start.checked_add(1).ok_or(Error::OffsetOverflow)?;
                        pairs.push((start, end));
                    }
                    pairs
                }
            };
            let offset_for = |base: BufferStride, element: u64| -> Result<u64, Error> {
                let base_offset = if indexed {
                    base.offset
                } else {
                    base.offset
                        .checked_add(u64::from(input.primitive_offset))
                        .ok_or(Error::OffsetOverflow)?
                };
                base_offset
                    .checked_add(
                        element
                            .checked_mul(base.stride)
                            .ok_or(Error::OffsetOverflow)?,
                    )
                    .ok_or(Error::OffsetOverflow)
            };
            let mut frame = Vec::with_capacity(input.primitive_count as usize);
            for (start, end) in pairs {
                let start_vertex = self.position(
                    input.vertices.buffer,
                    offset_for(input.vertices, start)?,
                    &format,
                )?;
                let end_vertex = self.position(
                    input.vertices.buffer,
                    offset_for(input.vertices, end)?,
                    &format,
                )?;
                let start_radius = self.radius(
                    input.radius.buffer,
                    offset_for(input.radius, start)?,
                    &radius_format,
                )?;
                let end_radius = self.radius(
                    input.radius.buffer,
                    offset_for(input.radius, end)?,
                    &radius_format,
                )?;
                frame.push(LinearSweptSphere {
                    vertices: [start_vertex, end_vertex],
                    radii: [start_radius, end_radius],
                });
            }
            keyframes.push(frame);
        }
        Ok(LinearSweptSpheres {
            flags: input.flags,
            vertices: input.vertices,
            vertex_format: input.vertex_format,
            radius: input.radius,
            radius_format: input.radius_format,
            index: input.index,
            index_stride: input.index_stride,
            indexing_mode: input.indexing_mode,
            end_caps_mode: input.end_caps_mode,
            primitive_count: input.primitive_count,
            primitive_offset: input.primitive_offset,
            first_vertex: input.first_vertex,
            indirect: input.indirect,
            keyframes,
        })
    }

    fn dense_geometry_format_triangles(
        &self,
        key: StructureKey,
        index: usize,
        input: &DenseGeometryFormatTrianglesGeometryInput,
    ) -> Result<DenseGeometryFormatTriangles, Error> {
        if input.format != lampas_model::vulkan::acceleration::COMPRESSED_TRIANGLE_FORMAT_DGF1_AMDX
        {
            return Err(crate::dense_geometry::Error::UnsupportedFormat {
                format: input.format,
            }
            .into());
        }
        if !input.data_size.is_multiple_of(
            lampas_model::vulkan::acceleration::COMPRESSED_TRIANGLE_FORMAT_DGF1_BYTE_STRIDE_AMDX,
        ) {
            return Err(crate::dense_geometry::Error::DataSize {
                size: input.data_size,
            }
            .into());
        }
        let keyframes = if input.data_size == 0 {
            if input.num_triangles != 0 || input.num_vertices != 0 {
                return Err(crate::dense_geometry::Error::DataSize { size: 0 }.into());
            }
            vec![Vec::new()]
        } else {
            if input.compressed_data.buffer.is_none() {
                return Err(Error::MissingDenseGeometryData {
                    id: key.id,
                    offset: key.offset,
                    geometry: index,
                });
            }
            let bytes = self.region(
                input.compressed_data.buffer,
                input.compressed_data.offset,
                input.data_size,
            )?;
            let decoded = crate::dense_geometry::decode(
                bytes,
                input.format,
                input.num_triangles,
                input.num_vertices,
            )?;
            vec![
                decoded
                    .triangles
                    .into_iter()
                    .map(|vertices| Triangle { vertices })
                    .collect(),
            ]
        };
        Ok(DenseGeometryFormatTriangles {
            flags: input.flags,
            compressed_data: input.compressed_data,
            data_size: input.data_size,
            num_triangles: input.num_triangles,
            num_vertices: input.num_vertices,
            max_primitive_index: input.max_primitive_index,
            max_geometry_index: input.max_geometry_index,
            format: input.format,
            keyframes,
        })
    }

    fn motion_transforms(
        &self,
        key: StructureKey,
        source: &InstancesInput,
        start: u32,
        count: u32,
        transform_layout: TransformLayout,
    ) -> Result<Vec<[[f32; 4]; 3]>, Error> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let motion = source.motion.ok_or(Error::MissingMotionTransformBuffer {
            id: key.id,
            offset: key.offset,
        })?;
        let buffer = motion.buffer.ok_or(Error::MissingMotionTransformBuffer {
            id: key.id,
            offset: key.offset,
        })?;
        let end = u64::from(start)
            .checked_add(u64::from(count))
            .ok_or(Error::OffsetOverflow)?;
        if end > motion.count {
            return Err(Error::MotionTransformRange {
                id: key.id,
                offset: key.offset,
                start,
                end,
                count: motion.count,
            });
        }
        let size = match motion.layout {
            MotionTransformLayout::PackedFloat4x3 => 48u64,
            MotionTransformLayout::Component => 64u64,
        };
        if motion.stride < size {
            return Err(Error::ShortStride {
                stride: motion.stride,
                size,
            });
        }
        let mut transforms = Vec::with_capacity(count as usize);
        for index in 0..count {
            let element = u64::from(start) + u64::from(index);
            let offset = buffer
                .offset
                .checked_add(
                    element
                        .checked_mul(motion.stride)
                        .ok_or(Error::OffsetOverflow)?,
                )
                .ok_or(Error::OffsetOverflow)?;
            let bytes = self.region(buffer.buffer, offset, size)?;
            let matrix = match motion.layout {
                MotionTransformLayout::PackedFloat4x3 => transform3x4(bytes, transform_layout),
                MotionTransformLayout::Component => component_transform(bytes),
            };
            transforms.push(matrix);
        }
        Ok(transforms)
    }

    fn instances(
        &self,
        key: StructureKey,
        source: &InstancesInput,
    ) -> Result<Vec<Instance>, Error> {
        if source.count == 0 {
            return Ok(Vec::new());
        }
        let base = source
            .data
            .offset
            .checked_add(u64::from(source.primitive_offset))
            .ok_or(Error::OffsetOverflow)?;
        let mut instances = Vec::new();
        match &source.layout {
            InstanceLayout::Explicit(entries) => {
                for entry in entries {
                    instances.push(Instance {
                        transform: entry.transform,
                        custom_index: entry.custom_index,
                        mask: entry.mask,
                        sbt_offset: entry.sbt_offset,
                        flags: entry.flags,
                        reference: entry.reference,
                        structure: self.resolve_reference(entry.reference),
                        motion: None,
                    });
                }
            }
            InstanceLayout::Vulkan | InstanceLayout::ArrayOfPointers => {
                let array_of_pointers = matches!(source.layout, InstanceLayout::ArrayOfPointers);
                for index in 0..source.count {
                    let (buffer, offset) = if array_of_pointers {
                        let pointer_offset = base
                            .checked_add(
                                u64::from(index)
                                    .checked_mul(8)
                                    .ok_or(Error::OffsetOverflow)?,
                            )
                            .ok_or(Error::OffsetOverflow)?;
                        let bytes = self.region(source.data.buffer, pointer_offset, 8)?;
                        let pointer = u64::from_le_bytes([
                            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6],
                            bytes[7],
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
                        bytes[56], bytes[57], bytes[58], bytes[59], bytes[60], bytes[61],
                        bytes[62], bytes[63],
                    ]);
                    instances.push(Instance {
                        transform: transform3x4(&bytes[..48], TransformLayout::RowMajor),
                        custom_index: word & 0x00ff_ffff,
                        mask: word >> 24,
                        sbt_offset: word2 & 0x00ff_ffff,
                        flags: word2 >> 24,
                        reference,
                        structure: self.resolve_reference(reference),
                        motion: None,
                    });
                }
            }
            InstanceLayout::Metal {
                descriptor_type,
                stride,
                transform_layout,
                structures,
                resource_structures,
            } => {
                let size = match descriptor_type {
                    0 => 64u64,
                    1 => 68,
                    2 => 44,
                    3 => 72,
                    4 => 48,
                    other => {
                        return Err(Error::UnsupportedInstanceDescriptorType {
                            descriptor_type: *other,
                        });
                    }
                };
                if *stride < size {
                    return Err(Error::ShortStride {
                        stride: *stride,
                        size,
                    });
                }
                for index in 0..source.count {
                    let offset = base
                        .checked_add(
                            u64::from(index)
                                .checked_mul(*stride)
                                .ok_or(Error::OffsetOverflow)?,
                        )
                        .ok_or(Error::OffsetOverflow)?;
                    let bytes = self.region(source.data.buffer, offset, size)?;
                    let instance = match *descriptor_type {
                        0 | 1 => {
                            let transform = transform3x4(&bytes[..48], *transform_layout);
                            let options =
                                u32::from_le_bytes([bytes[48], bytes[49], bytes[50], bytes[51]]);
                            let mask =
                                u32::from_le_bytes([bytes[52], bytes[53], bytes[54], bytes[55]]);
                            let table_offset =
                                u32::from_le_bytes([bytes[56], bytes[57], bytes[58], bytes[59]]);
                            let structure_index =
                                u32::from_le_bytes([bytes[60], bytes[61], bytes[62], bytes[63]]);
                            let user_id = if *descriptor_type == 1 {
                                u32::from_le_bytes([bytes[64], bytes[65], bytes[66], bytes[67]])
                            } else {
                                0
                            };
                            let structure = structures
                                .get(structure_index as usize)
                                .map(|id| StructureKey { id: *id, offset: 0 });
                            Instance {
                                transform,
                                custom_index: user_id,
                                mask,
                                sbt_offset: table_offset,
                                flags: options,
                                reference: u64::from(structure_index),
                                structure,
                                motion: None,
                            }
                        }
                        2 => {
                            let options =
                                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                            let mask = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
                            let table_offset =
                                u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
                            let structure_index =
                                u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
                            let user_id =
                                u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
                            let start_index =
                                u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
                            let count =
                                u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
                            let start_border =
                                u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]);
                            let end_border =
                                u32::from_le_bytes([bytes[32], bytes[33], bytes[34], bytes[35]]);
                            let start_time = float(&bytes[36..40], 0);
                            let end_time = float(&bytes[40..44], 0);
                            let transforms = self.motion_transforms(
                                key,
                                source,
                                start_index,
                                count,
                                *transform_layout,
                            )?;
                            let transform =
                                transforms.first().copied().unwrap_or(identity_transform());
                            let structure = structures
                                .get(structure_index as usize)
                                .map(|id| StructureKey { id: *id, offset: 0 });
                            Instance {
                                transform,
                                custom_index: user_id,
                                mask,
                                sbt_offset: table_offset,
                                flags: options,
                                reference: u64::from(structure_index),
                                structure,
                                motion: Some(InstanceMotion {
                                    transforms,
                                    start_border_mode: start_border,
                                    end_border_mode: end_border,
                                    start_time,
                                    end_time,
                                }),
                            }
                        }
                        3 => {
                            let transform = transform3x4(&bytes[..48], *transform_layout);
                            let options =
                                u32::from_le_bytes([bytes[48], bytes[49], bytes[50], bytes[51]]);
                            let mask =
                                u32::from_le_bytes([bytes[52], bytes[53], bytes[54], bytes[55]]);
                            let table_offset =
                                u32::from_le_bytes([bytes[56], bytes[57], bytes[58], bytes[59]]);
                            let user_id =
                                u32::from_le_bytes([bytes[60], bytes[61], bytes[62], bytes[63]]);
                            let resource_id = u64::from_le_bytes([
                                bytes[64], bytes[65], bytes[66], bytes[67], bytes[68], bytes[69],
                                bytes[70], bytes[71],
                            ]);
                            Instance {
                                transform,
                                custom_index: user_id,
                                mask,
                                sbt_offset: table_offset,
                                flags: options,
                                reference: resource_id,
                                structure: resource_structures
                                    .get(&resource_id)
                                    .map(|id| StructureKey { id: *id, offset: 0 }),
                                motion: None,
                            }
                        }
                        4 => {
                            let options =
                                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                            let mask = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
                            let table_offset =
                                u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
                            let user_id =
                                u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
                            let resource_id = u64::from_le_bytes([
                                bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21],
                                bytes[22], bytes[23],
                            ]);
                            let start_index =
                                u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
                            let count =
                                u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]);
                            let start_border =
                                u32::from_le_bytes([bytes[32], bytes[33], bytes[34], bytes[35]]);
                            let end_border =
                                u32::from_le_bytes([bytes[36], bytes[37], bytes[38], bytes[39]]);
                            let start_time = float(&bytes[40..44], 0);
                            let end_time = float(&bytes[44..48], 0);
                            let transforms = self.motion_transforms(
                                key,
                                source,
                                start_index,
                                count,
                                *transform_layout,
                            )?;
                            let transform =
                                transforms.first().copied().unwrap_or(identity_transform());
                            Instance {
                                transform,
                                custom_index: user_id,
                                mask,
                                sbt_offset: table_offset,
                                flags: options,
                                reference: resource_id,
                                structure: resource_structures
                                    .get(&resource_id)
                                    .map(|id| StructureKey { id: *id, offset: 0 }),
                                motion: Some(InstanceMotion {
                                    transforms,
                                    start_border_mode: start_border,
                                    end_border_mode: end_border,
                                    start_time,
                                    end_time,
                                }),
                            }
                        }
                        _ => unreachable!("descriptor type checked above"),
                    };
                    instances.push(instance);
                }
            }
        }
        Ok(instances)
    }
}

fn identity_transform() -> [[f32; 4]; 3] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

fn component_transform(data: &[u8]) -> [[f32; 4]; 3] {
    let scale = [float(data, 0), float(data, 4), float(data, 8)];
    let shear = [float(data, 12), float(data, 16), float(data, 20)];
    let pivot = [float(data, 24), float(data, 28), float(data, 32)];
    let quaternion = [
        float(data, 36),
        float(data, 40),
        float(data, 44),
        float(data, 48),
    ];
    let translation = [float(data, 52), float(data, 56), float(data, 60)];
    let apply = |point: [f32; 3]| -> [f32; 3] {
        let scaled = [
            point[0] * scale[0],
            point[1] * scale[1],
            point[2] * scale[2],
        ];
        let sheared = [
            scaled[0] + shear[0] * scaled[1] + shear[1] * scaled[2],
            scaled[1] + shear[2] * scaled[2],
            scaled[2],
        ];
        let pivot_applied = [
            sheared[0] + pivot[0],
            sheared[1] + pivot[1],
            sheared[2] + pivot[2],
        ];
        let norm = (quaternion[0] * quaternion[0]
            + quaternion[1] * quaternion[1]
            + quaternion[2] * quaternion[2]
            + quaternion[3] * quaternion[3])
            .sqrt();
        let (x, y, z, w) = if norm > 0.0 {
            (
                quaternion[0] / norm,
                quaternion[1] / norm,
                quaternion[2] / norm,
                quaternion[3] / norm,
            )
        } else {
            (0.0, 0.0, 0.0, 1.0)
        };
        let [px, py, pz] = pivot_applied;
        let ix = w * px + y * pz - z * py;
        let iy = w * py + z * px - x * pz;
        let iz = w * pz + x * py - y * px;
        let iw = -x * px - y * py - z * pz;
        let rotated = [
            ix * w + iw * -x + iy * -z - iz * -y,
            iy * w + iw * -y + iz * -x - ix * -z,
            iz * w + iw * -z + ix * -y - iy * -x,
        ];
        [
            rotated[0] + translation[0],
            rotated[1] + translation[1],
            rotated[2] + translation[2],
        ]
    };
    let origin = apply([0.0, 0.0, 0.0]);
    let x_axis = apply([1.0, 0.0, 0.0]);
    let y_axis = apply([0.0, 1.0, 0.0]);
    let z_axis = apply([0.0, 0.0, 1.0]);
    [
        [
            x_axis[0] - origin[0],
            y_axis[0] - origin[0],
            z_axis[0] - origin[0],
            origin[0],
        ],
        [
            x_axis[1] - origin[1],
            y_axis[1] - origin[1],
            z_axis[1] - origin[1],
            origin[1],
        ],
        [
            x_axis[2] - origin[2],
            y_axis[2] - origin[2],
            z_axis[2] - origin[2],
            origin[2],
        ],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floats(values: &[f32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn u16s(values: &[u16]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn slice(raw: u32) -> BufferSlice {
        BufferSlice {
            buffer: ObjectId::from_raw(raw),
            offset: 0,
        }
    }

    #[test]
    fn decodes_spheres_and_linear_swept_spheres_indexing_modes() {
        let vector_format = PixelFormat::from_vulkan_code(106).unwrap();
        let radius_format = PixelFormat::from_vulkan_code(100).unwrap();
        let mut contents = BTreeMap::new();
        contents.insert(
            ObjectId::from_raw(1),
            floats(&[0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
        );
        contents.insert(ObjectId::from_raw(2), floats(&[0.1, 0.2, 0.3]));
        contents.insert(ObjectId::from_raw(3), u16s(&[1, 0]));
        contents.insert(
            ObjectId::from_raw(4),
            floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]),
        );
        contents.insert(ObjectId::from_raw(5), floats(&[0.1, 0.2, 0.15, 0.25]));
        contents.insert(ObjectId::from_raw(6), u16s(&[1, 0, 3, 2]));
        contents.insert(ObjectId::from_raw(7), u16s(&[0, 2]));
        let spheres = |index: Option<BufferSlice>, first_vertex: u32| {
            GeometryInput::Spheres(SpheresGeometryInput {
                flags: 0,
                vertices: BufferStride {
                    buffer: ObjectId::from_raw(1),
                    offset: 0,
                    stride: 12,
                },
                vertex_format: vector_format,
                radius: BufferStride {
                    buffer: ObjectId::from_raw(2),
                    offset: 0,
                    stride: 4,
                },
                radius_format,
                index: index.map(|slice| IndexBuffer {
                    slice,
                    format: IndexFormat::U16,
                    stride: 0,
                }),
                index_stride: 2,
                primitive_count: 2,
                primitive_offset: 0,
                first_vertex,
                indirect: false,
            })
        };
        let lss = |index: BufferSlice, indexing_mode: u32| {
            GeometryInput::LinearSweptSpheres(LinearSweptSpheresGeometryInput {
                flags: 0,
                vertices: BufferStride {
                    buffer: ObjectId::from_raw(4),
                    offset: 0,
                    stride: 12,
                },
                vertex_format: vector_format,
                radius: BufferStride {
                    buffer: ObjectId::from_raw(5),
                    offset: 0,
                    stride: 4,
                },
                radius_format,
                index: Some(IndexBuffer {
                    slice: index,
                    format: IndexFormat::U16,
                    stride: 0,
                }),
                index_stride: 2,
                indexing_mode,
                end_caps_mode: 1,
                primitive_count: 2,
                primitive_offset: 0,
                first_vertex: 0,
                indirect: false,
            })
        };
        let input = Input {
            frame: 1,
            structures: vec![StructureInput {
                event: 1,
                key: StructureKey {
                    id: ObjectId::from_raw(20),
                    offset: 0,
                },
                kind: StructureKind::BottomLevel,
                flags: 0,
                geometries: vec![
                    spheres(Some(slice(3)), 1),
                    spheres(None, 1),
                    lss(slice(6), 0),
                    lss(slice(7), 1),
                ],
                instances: None,
                source: None,
            }],
            ..Input::default()
        };
        let scene = input.decode(&contents).unwrap();
        let structure = &scene.structures[0];
        let Geometry::Spheres(indexed) = &structure.geometries[0] else {
            panic!("expected indexed spheres");
        };
        let Geometry::Spheres(unindexed) = &structure.geometries[1] else {
            panic!("expected unindexed spheres");
        };
        let indexed_frame = &indexed.keyframes[0];
        assert_eq!(indexed_frame.len(), 2);
        assert_eq!(indexed_frame[0].center, [4.0, 5.0, 6.0]);
        assert!((indexed_frame[0].radius - 0.3).abs() < 1e-6);
        assert_eq!(indexed_frame[1].center, [1.0, 2.0, 3.0]);
        assert!((indexed_frame[1].radius - 0.2).abs() < 1e-6);
        let unindexed_frame = &unindexed.keyframes[0];
        assert_eq!(unindexed_frame.len(), 2);
        assert_eq!(unindexed_frame[0].center, [1.0, 2.0, 3.0]);
        assert!((unindexed_frame[0].radius - 0.2).abs() < 1e-6);
        assert_eq!(unindexed_frame[1].center, [4.0, 5.0, 6.0]);
        assert!((unindexed_frame[1].radius - 0.3).abs() < 1e-6);
        let Geometry::LinearSweptSpheres(list) = &structure.geometries[2] else {
            panic!("expected list linear swept spheres");
        };
        let Geometry::LinearSweptSpheres(successive) = &structure.geometries[3] else {
            panic!("expected successive linear swept spheres");
        };
        assert_eq!(list.indexing_mode, 0);
        assert_eq!(successive.indexing_mode, 1);
        let list_frame = &list.keyframes[0];
        assert_eq!(list_frame[0].vertices, [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0]]);
        assert!((list_frame[0].radii[0] - 0.2).abs() < 1e-6);
        assert_eq!(list_frame[1].vertices, [[1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
        let successive_frame = &successive.keyframes[0];
        assert_eq!(
            successive_frame[0].vertices,
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]
        );
        assert_eq!(
            successive_frame[1].vertices,
            [[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]
        );
        assert!((successive_frame[1].radii[1] - 0.25).abs() < 1e-6);
    }
}
