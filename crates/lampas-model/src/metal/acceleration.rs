use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_option_u64, get_vec, put_option_u64, put_vec};
use crate::error::Result;

use super::pipeline::unknown_tag;

pub const INSTANCE_DESCRIPTOR_DEFAULT: u32 = 0;
pub const INSTANCE_DESCRIPTOR_USER_ID: u32 = 1;
pub const INSTANCE_DESCRIPTOR_MOTION: u32 = 2;
pub const INSTANCE_DESCRIPTOR_INDIRECT: u32 = 3;
pub const INSTANCE_DESCRIPTOR_INDIRECT_MOTION: u32 = 4;
pub const MOTION_TRANSFORM_PACKED_FLOAT4X3: u32 = 0;
pub const MOTION_TRANSFORM_COMPONENT: u32 = 1;
pub const MATRIX_LAYOUT_COLUMN_MAJOR: u32 = 0;
pub const MATRIX_LAYOUT_ROW_MAJOR: u32 = 1;
pub const INDEX_TYPE_UINT16: u32 = 0;
pub const INDEX_TYPE_UINT32: u32 = 1;

pub const VERTEX_FORMAT_FLOAT: u32 = 28;
pub const VERTEX_FORMAT_FLOAT2: u32 = 29;
pub const VERTEX_FORMAT_FLOAT3: u32 = 30;
pub const VERTEX_FORMAT_FLOAT4: u32 = 31;
pub const VERTEX_FORMAT_HALF2: u32 = 25;
pub const VERTEX_FORMAT_HALF3: u32 = 26;
pub const VERTEX_FORMAT_HALF4: u32 = 27;

pub fn vertex_format_size(code: u32) -> Option<u64> {
    match code {
        1 | 4 | 7 | 10 => Some(2),
        2 | 5 | 8 | 11 => Some(3),
        3 | 6 | 9 | 12 => Some(4),
        13 | 16 | 19 | 22 => Some(4),
        14 | 17 | 20 | 23 => Some(6),
        15 | 18 | 21 | 24 => Some(8),
        25 => Some(4),
        26 => Some(6),
        27 => Some(8),
        28 => Some(4),
        29 => Some(8),
        30 => Some(12),
        31 => Some(16),
        32..=39 => Some(u64::from(code - 31) * 4),
        40..=42 => Some(4),
        45..=48 => Some(1),
        49..=53 => Some(2),
        54..=55 => Some(4),
        _ => None,
    }
}

pub const fn instance_descriptor_size(descriptor_type: u32) -> Option<u64> {
    match descriptor_type {
        INSTANCE_DESCRIPTOR_DEFAULT => Some(64),
        INSTANCE_DESCRIPTOR_USER_ID => Some(68),
        INSTANCE_DESCRIPTOR_MOTION => Some(44),
        INSTANCE_DESCRIPTOR_INDIRECT => Some(72),
        INSTANCE_DESCRIPTOR_INDIRECT_MOTION => Some(48),
        _ => None,
    }
}

pub const fn motion_transform_size(transform_type: u32) -> Option<u64> {
    match transform_type {
        MOTION_TRANSFORM_PACKED_FLOAT4X3 => Some(48),
        MOTION_TRANSFORM_COMPONENT => Some(64),
        _ => None,
    }
}

pub const fn instance_descriptor_has_motion(descriptor_type: u32) -> bool {
    matches!(
        descriptor_type,
        INSTANCE_DESCRIPTOR_MOTION | INSTANCE_DESCRIPTOR_INDIRECT_MOTION
    )
}

pub const fn instance_descriptor_uses_resource_id(descriptor_type: u32) -> bool {
    matches!(
        descriptor_type,
        INSTANCE_DESCRIPTOR_INDIRECT | INSTANCE_DESCRIPTOR_INDIRECT_MOTION
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferSlice {
    pub buffer: ObjectId,
    pub offset: u64,
}

impl BufferSlice {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.buffer.raw());
        writer.u64(self.offset);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
        })
    }
}

fn put_option_slice(writer: &mut Writer, value: Option<BufferSlice>) {
    match value {
        Some(slice) => {
            writer.bool(true);
            slice.encode(writer);
        }
        None => writer.bool(false),
    }
}

fn get_option_slice(reader: &mut Reader<'_>) -> Result<Option<BufferSlice>> {
    Ok(if reader.bool()? {
        Some(BufferSlice::decode(reader)?)
    } else {
        None
    })
}

fn put_slices(writer: &mut Writer, slices: &[BufferSlice]) -> Result<()> {
    put_vec(writer, slices, |writer, slice| {
        slice.encode(writer);
        Ok(())
    })
}

fn get_slices(reader: &mut Reader<'_>) -> Result<Vec<BufferSlice>> {
    get_vec(reader, BufferSlice::decode)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriangleGeometry {
    pub vertex_buffers: Vec<BufferSlice>,
    pub vertex_stride: u64,
    pub vertex_format: u32,
    pub index_buffer: Option<BufferSlice>,
    pub index_type: u32,
    pub triangle_count: u64,
    pub transformation_matrix: Option<BufferSlice>,
    pub transformation_matrix_layout: u32,
}

impl TriangleGeometry {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_slices(writer, &self.vertex_buffers)?;
        writer.u64(self.vertex_stride);
        writer.u32(self.vertex_format);
        put_option_slice(writer, self.index_buffer);
        writer.u32(self.index_type);
        writer.u64(self.triangle_count);
        put_option_slice(writer, self.transformation_matrix);
        writer.u32(self.transformation_matrix_layout);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            vertex_buffers: get_slices(reader)?,
            vertex_stride: reader.u64()?,
            vertex_format: reader.u32()?,
            index_buffer: get_option_slice(reader)?,
            index_type: reader.u32()?,
            triangle_count: reader.u64()?,
            transformation_matrix: get_option_slice(reader)?,
            transformation_matrix_layout: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundingBoxGeometry {
    pub bounding_box_buffers: Vec<BufferSlice>,
    pub stride: u64,
    pub count: u64,
}

impl BoundingBoxGeometry {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_slices(writer, &self.bounding_box_buffers)?;
        writer.u64(self.stride);
        writer.u64(self.count);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            bounding_box_buffers: get_slices(reader)?,
            stride: reader.u64()?,
            count: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeometryKind {
    Triangles(TriangleGeometry),
    BoundingBoxes(BoundingBoxGeometry),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeometryDescriptor {
    pub intersection_function_table_offset: u32,
    pub opaque: bool,
    pub allow_duplicate_intersection_function_invocation: bool,
    pub primitive_data_buffer: Option<BufferSlice>,
    pub primitive_data_stride: u64,
    pub primitive_data_element_size: u64,
    pub geometry: GeometryKind,
}

impl GeometryDescriptor {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.intersection_function_table_offset);
        writer.bool(self.opaque);
        writer.bool(self.allow_duplicate_intersection_function_invocation);
        put_option_slice(writer, self.primitive_data_buffer);
        writer.u64(self.primitive_data_stride);
        writer.u64(self.primitive_data_element_size);
        match &self.geometry {
            GeometryKind::Triangles(triangles) => {
                writer.u8(0);
                triangles.encode(writer)?;
            }
            GeometryKind::BoundingBoxes(boxes) => {
                writer.u8(1);
                boxes.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let intersection_function_table_offset = reader.u32()?;
        let opaque = reader.bool()?;
        let allow_duplicate_intersection_function_invocation = reader.bool()?;
        let primitive_data_buffer = get_option_slice(reader)?;
        let primitive_data_stride = reader.u64()?;
        let primitive_data_element_size = reader.u64()?;
        let geometry = match reader.u8()? {
            0 => GeometryKind::Triangles(TriangleGeometry::decode(reader)?),
            1 => GeometryKind::BoundingBoxes(BoundingBoxGeometry::decode(reader)?),
            value => return Err(unknown_tag("metal acceleration geometry", value)),
        };
        Ok(Self {
            intersection_function_table_offset,
            opaque,
            allow_duplicate_intersection_function_invocation,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrimitiveDescriptor {
    pub usage: u64,
    pub motion_start_border_mode: u32,
    pub motion_end_border_mode: u32,
    pub motion_start_time_bits: u32,
    pub motion_end_time_bits: u32,
    pub motion_keyframe_count: u32,
    pub geometries: Vec<GeometryDescriptor>,
}

impl PrimitiveDescriptor {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.usage);
        writer.u32(self.motion_start_border_mode);
        writer.u32(self.motion_end_border_mode);
        writer.u32(self.motion_start_time_bits);
        writer.u32(self.motion_end_time_bits);
        writer.u32(self.motion_keyframe_count);
        put_vec(writer, &self.geometries, |writer, geometry| {
            geometry.encode(writer)
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            usage: reader.u64()?,
            motion_start_border_mode: reader.u32()?,
            motion_end_border_mode: reader.u32()?,
            motion_start_time_bits: reader.u32()?,
            motion_end_time_bits: reader.u32()?,
            motion_keyframe_count: reader.u32()?,
            geometries: get_vec(reader, GeometryDescriptor::decode)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceDescriptorForm {
    Instance,
    IndirectInstance,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceCount {
    Direct {
        count: u64,
    },
    Indirect {
        max_count: u64,
        buffer: Option<BufferSlice>,
    },
}

impl InstanceCount {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Direct { count } => {
                writer.u8(0);
                writer.u64(*count);
            }
            Self::Indirect { max_count, buffer } => {
                writer.u8(1);
                writer.u64(*max_count);
                put_option_slice(writer, *buffer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Direct {
                count: reader.u64()?,
            }),
            1 => Ok(Self::Indirect {
                max_count: reader.u64()?,
                buffer: get_option_slice(reader)?,
            }),
            value => Err(unknown_tag("metal instance count", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionTransformDescriptor {
    pub buffer: Option<BufferSlice>,
    pub count: u64,
    pub transform_type: u32,
    pub stride: u64,
    pub count_buffer: Option<BufferSlice>,
}

impl MotionTransformDescriptor {
    fn encode(&self, writer: &mut Writer) {
        put_option_slice(writer, self.buffer);
        writer.u64(self.count);
        writer.u32(self.transform_type);
        writer.u64(self.stride);
        put_option_slice(writer, self.count_buffer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: get_option_slice(reader)?,
            count: reader.u64()?,
            transform_type: reader.u32()?,
            stride: reader.u64()?,
            count_buffer: get_option_slice(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceDescriptor {
    pub usage: u64,
    pub form: InstanceDescriptorForm,
    pub instance_descriptor_type: u32,
    pub instance_descriptor_buffer: Option<BufferSlice>,
    pub instance_descriptor_stride: u64,
    pub count: InstanceCount,
    pub instanced_acceleration_structures: Vec<ObjectId>,
    pub resource_structures: BTreeMap<u64, ObjectId>,
    pub motion_transforms: Option<MotionTransformDescriptor>,
    pub transformation_matrix_layout: u32,
}

impl InstanceDescriptor {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.usage);
        writer.u8(match self.form {
            InstanceDescriptorForm::Instance => 0,
            InstanceDescriptorForm::IndirectInstance => 1,
        });
        writer.u32(self.instance_descriptor_type);
        put_option_slice(writer, self.instance_descriptor_buffer);
        writer.u64(self.instance_descriptor_stride);
        self.count.encode(writer);
        put_vec(
            writer,
            &self.instanced_acceleration_structures,
            |writer, structure| {
                writer.u32(structure.raw());
                Ok(())
            },
        )?;
        writer.count(self.resource_structures.len())?;
        for (&resource_id, structure) in &self.resource_structures {
            writer.u64(resource_id);
            writer.u32(structure.raw());
        }
        match &self.motion_transforms {
            Some(motion) => {
                writer.bool(true);
                motion.encode(writer);
            }
            None => writer.bool(false),
        }
        writer.u32(self.transformation_matrix_layout);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let usage = reader.u64()?;
        let form = match reader.u8()? {
            0 => InstanceDescriptorForm::Instance,
            1 => InstanceDescriptorForm::IndirectInstance,
            value => return Err(unknown_tag("metal instance descriptor form", value)),
        };
        let instance_descriptor_type = reader.u32()?;
        let instance_descriptor_buffer = get_option_slice(reader)?;
        let instance_descriptor_stride = reader.u64()?;
        let count = InstanceCount::decode(reader)?;
        let instanced_acceleration_structures =
            get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?;
        let resource_structures = get_vec(reader, |reader| {
            Ok((reader.u64()?, ObjectId::from_raw(reader.u32()?)))
        })?;
        let motion_transforms = if reader.bool()? {
            Some(MotionTransformDescriptor::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            usage,
            form,
            instance_descriptor_type,
            instance_descriptor_buffer,
            instance_descriptor_stride,
            count,
            instanced_acceleration_structures,
            resource_structures: resource_structures.into_iter().collect(),
            motion_transforms,
            transformation_matrix_layout: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccelerationStructureDescriptor {
    Primitive(PrimitiveDescriptor),
    Instance(InstanceDescriptor),
}

impl AccelerationStructureDescriptor {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Primitive(primitive) => {
                writer.u8(0);
                primitive.encode(writer)?;
            }
            Self::Instance(instance) => {
                writer.u8(1);
                instance.encode(writer)?;
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Primitive(PrimitiveDescriptor::decode(reader)?)),
            1 => Ok(Self::Instance(InstanceDescriptor::decode(reader)?)),
            value => Err(unknown_tag("metal acceleration descriptor", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccelerationStructureDesc {
    pub size: u64,
    pub descriptor: Option<AccelerationStructureDescriptor>,
}

impl AccelerationStructureDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.size);
        match &self.descriptor {
            Some(descriptor) => {
                writer.bool(true);
                descriptor.encode(writer)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let size = reader.u64()?;
        let descriptor = if reader.bool()? {
            Some(AccelerationStructureDescriptor::decode(reader)?)
        } else {
            None
        };
        Ok(Self { size, descriptor })
    }
}

pub fn encode_optional_u64(writer: &mut Writer, value: Option<u64>) -> Result<()> {
    put_option_u64(writer, value);
    Ok(())
}

pub fn decode_optional_u64(reader: &mut Reader<'_>) -> Result<Option<u64>> {
    get_option_u64(reader)
}
