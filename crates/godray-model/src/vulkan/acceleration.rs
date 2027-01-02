use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::get_vec;
use crate::error::{Error, Result};
use crate::vulkan::command::{
    BufferSlice, SbtRegion, get_buffer_slice, get_optional_slice, get_sbt_region, put_buffer_slice,
    put_optional_slice, put_sbt_region,
};

pub const CLUSTER_OP_MOVE_OBJECTS: u32 = 0;
pub const CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL: u32 = 1;
pub const CLUSTER_OP_BUILD_TRIANGLE_CLUSTER: u32 = 2;
pub const CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE: u32 = 3;
pub const CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER: u32 = 4;
pub const CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES: u32 = 5;

pub const CLUSTER_OP_MODE_IMPLICIT_DESTINATIONS: u32 = 0;
pub const CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS: u32 = 1;
pub const CLUSTER_OP_MODE_COMPUTE_SIZES: u32 = 2;

pub const CLUSTER_STRUCTURE_TYPE_TRIANGLE_CLUSTER: u32 = 1;

pub const ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR: u32 = 0;
pub const ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR: u32 = 1;
pub const ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR: u32 = 2;
pub const ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX: u32 = 1_000_648_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_MULTI_LEVEL_ACCELERATION_STRUCTURE_FEATURES_AMDX: i32 =
    1_000_648_000;
pub const PIPELINE_CREATE_2_RAY_TRACING_ALLOW_MULTI_LEVEL_ACCELERATION_STRUCTURES_BIT_AMDX: u64 =
    0x8000_0000_0000;
pub const ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR: u32 = 1_000_623_000;
pub const GEOMETRY_TYPE_MICROMAP_KHR: u32 = 1_000_623_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_OPACITY_MICROMAP_FEATURES_KHR: i32 = 1_000_623_000;
pub const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_MICROMAP_DATA_KHR: i32 = 1_000_623_002;
pub const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_TRIANGLES_OPACITY_MICROMAP_KHR: i32 = 1_000_623_003;
pub const GEOMETRY_TYPE_SPHERES_NV: u32 = 1_000_429_004;
pub const GEOMETRY_TYPE_LINEAR_SWEPT_SPHERES_NV: u32 = 1_000_429_005;
pub const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_LINEAR_SWEPT_SPHERES_DATA_NV: i32 =
    1_000_429_009;
pub const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_SPHERES_DATA_NV: i32 = 1_000_429_010;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_LINEAR_SWEPT_SPHERES_FEATURES_NV: i32 =
    1_000_429_008;
pub const RAY_TRACING_LSS_INDEXING_MODE_LIST_NV: u32 = 0;
pub const RAY_TRACING_LSS_INDEXING_MODE_SUCCESSIVE_NV: u32 = 1;
pub const RAY_TRACING_LSS_PRIMITIVE_END_CAPS_MODE_NONE_NV: u32 = 0;
pub const RAY_TRACING_LSS_PRIMITIVE_END_CAPS_MODE_CHAINED_NV: u32 = 1;
pub const PIPELINE_CREATE_2_RAY_TRACING_ALLOW_SPHERES_AND_LINEAR_SWEPT_SPHERES_BIT_NV: u64 =
    0x2_0000_0000;
pub const GEOMETRY_TYPE_DENSE_GEOMETRY_FORMAT_TRIANGLES_AMDX: u32 = 1_000_478_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_DENSE_GEOMETRY_FORMAT_FEATURES_AMDX: i32 = 1_000_478_000;
pub const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_DENSE_GEOMETRY_FORMAT_TRIANGLES_DATA_AMDX: i32 =
    1_000_478_001;
pub const COMPRESSED_TRIANGLE_FORMAT_DGF1_AMDX: u32 = 0;
pub const COMPRESSED_TRIANGLE_FORMAT_DGF1_BYTE_ALIGNMENT_AMDX: u64 = 128;
pub const COMPRESSED_TRIANGLE_FORMAT_DGF1_BYTE_STRIDE_AMDX: u64 = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClusterInput {
    ClustersBottomLevel {
        max_total_cluster_count: u32,
        max_cluster_count_per_acceleration_structure: u32,
    },
    TriangleCluster {
        vertex_format: u32,
        max_geometry_index_value: u32,
        max_cluster_unique_geometry_count: u32,
        max_cluster_triangle_count: u32,
        max_cluster_vertex_count: u32,
        max_total_triangle_count: u32,
        max_total_vertex_count: u32,
        min_position_truncate_bit_count: u32,
    },
    MoveObjects {
        kind: u32,
        no_move_overlap: bool,
        max_moved_bytes: u64,
    },
}

impl ClusterInput {
    pub fn encode(&self, writer: &mut Writer) {
        match self {
            Self::ClustersBottomLevel {
                max_total_cluster_count,
                max_cluster_count_per_acceleration_structure,
            } => {
                writer.u8(0);
                writer.u32(*max_total_cluster_count);
                writer.u32(*max_cluster_count_per_acceleration_structure);
            }
            Self::TriangleCluster {
                vertex_format,
                max_geometry_index_value,
                max_cluster_unique_geometry_count,
                max_cluster_triangle_count,
                max_cluster_vertex_count,
                max_total_triangle_count,
                max_total_vertex_count,
                min_position_truncate_bit_count,
            } => {
                writer.u8(1);
                writer.u32(*vertex_format);
                writer.u32(*max_geometry_index_value);
                writer.u32(*max_cluster_unique_geometry_count);
                writer.u32(*max_cluster_triangle_count);
                writer.u32(*max_cluster_vertex_count);
                writer.u32(*max_total_triangle_count);
                writer.u32(*max_total_vertex_count);
                writer.u32(*min_position_truncate_bit_count);
            }
            Self::MoveObjects {
                kind,
                no_move_overlap,
                max_moved_bytes,
            } => {
                writer.u8(2);
                writer.u32(*kind);
                writer.bool(*no_move_overlap);
                writer.u64(*max_moved_bytes);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::ClustersBottomLevel {
                max_total_cluster_count: reader.u32()?,
                max_cluster_count_per_acceleration_structure: reader.u32()?,
            },
            1 => Self::TriangleCluster {
                vertex_format: reader.u32()?,
                max_geometry_index_value: reader.u32()?,
                max_cluster_unique_geometry_count: reader.u32()?,
                max_cluster_triangle_count: reader.u32()?,
                max_cluster_vertex_count: reader.u32()?,
                max_total_triangle_count: reader.u32()?,
                max_total_vertex_count: reader.u32()?,
                min_position_truncate_bit_count: reader.u32()?,
            },
            2 => Self::MoveObjects {
                kind: reader.u32()?,
                no_move_overlap: reader.bool()?,
                max_moved_bytes: reader.u64()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "cluster acceleration structure input",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClusterBuild {
    pub max_acceleration_structure_count: u32,
    pub flags: u32,
    pub op_type: u32,
    pub op_mode: u32,
    pub input: ClusterInput,
    pub dst_implicit: Option<BufferSlice>,
    pub scratch: BufferSlice,
    pub dst_addresses: SbtRegion,
    pub dst_sizes: SbtRegion,
    pub src_infos: SbtRegion,
    pub src_infos_count: Option<BufferSlice>,
    pub address_resolution_flags: u32,
}

impl ClusterBuild {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.max_acceleration_structure_count);
        writer.u32(self.flags);
        writer.u32(self.op_type);
        writer.u32(self.op_mode);
        self.input.encode(writer);
        put_optional_slice(writer, &self.dst_implicit);
        put_buffer_slice(writer, &self.scratch);
        put_sbt_region(writer, &self.dst_addresses);
        put_sbt_region(writer, &self.dst_sizes);
        put_sbt_region(writer, &self.src_infos);
        put_optional_slice(writer, &self.src_infos_count);
        writer.u32(self.address_resolution_flags);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            max_acceleration_structure_count: reader.u32()?,
            flags: reader.u32()?,
            op_type: reader.u32()?,
            op_mode: reader.u32()?,
            input: ClusterInput::decode(reader)?,
            dst_implicit: get_optional_slice(reader)?,
            scratch: get_buffer_slice(reader)?,
            dst_addresses: get_sbt_region(reader)?,
            dst_sizes: get_sbt_region(reader)?,
            src_infos: get_sbt_region(reader)?,
            src_infos_count: get_optional_slice(reader)?,
            address_resolution_flags: reader.u32()?,
        })
    }

    pub fn entry_size(op_type: u32) -> Option<u64> {
        match op_type {
            CLUSTER_OP_MOVE_OBJECTS => Some(8),
            CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL => Some(16),
            CLUSTER_OP_BUILD_TRIANGLE_CLUSTER => Some(64),
            CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE => Some(72),
            CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER => Some(32),
            CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES => Some(8),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartitionedBuild {
    pub flags: u32,
    pub instance_count: u32,
    pub max_instance_per_partition_count: u32,
    pub partition_count: u32,
    pub max_instance_in_global_partition_count: u32,
    pub enable_partition_translation: bool,
    pub source: Option<BufferSlice>,
    pub destination: BufferSlice,
    pub scratch: BufferSlice,
    pub src_infos: BufferSlice,
    pub src_infos_count: BufferSlice,
}

impl PartitionedBuild {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.instance_count);
        writer.u32(self.max_instance_per_partition_count);
        writer.u32(self.partition_count);
        writer.u32(self.max_instance_in_global_partition_count);
        writer.bool(self.enable_partition_translation);
        put_optional_slice(writer, &self.source);
        put_buffer_slice(writer, &self.destination);
        put_buffer_slice(writer, &self.scratch);
        put_buffer_slice(writer, &self.src_infos);
        put_buffer_slice(writer, &self.src_infos_count);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            instance_count: reader.u32()?,
            max_instance_per_partition_count: reader.u32()?,
            partition_count: reader.u32()?,
            max_instance_in_global_partition_count: reader.u32()?,
            enable_partition_translation: reader.bool()?,
            source: get_optional_slice(reader)?,
            destination: get_buffer_slice(reader)?,
            scratch: get_buffer_slice(reader)?,
            src_infos: get_buffer_slice(reader)?,
            src_infos_count: get_buffer_slice(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceRange {
    pub resource: ObjectId,
    pub offset: u64,
    pub size: u64,
    pub write: bool,
}

impl ResourceRange {
    pub fn read(resource: ObjectId, offset: u64, size: u64) -> Self {
        Self {
            resource,
            offset,
            size,
            write: false,
        }
    }

    pub fn write(resource: ObjectId, offset: u64, size: u64) -> Self {
        Self {
            resource,
            offset,
            size,
            write: true,
        }
    }

    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.resource.raw());
        writer.u64(self.offset);
        writer.u64(self.size);
        writer.bool(self.write);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: crate::vulkan::command::read_object(reader)?,
            offset: reader.u64()?,
            size: reader.u64()?,
            write: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressPatch {
    pub buffer: ObjectId,
    pub offset: u64,
}

impl AddressPatch {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.buffer.raw());
        writer.u64(self.offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: crate::vulkan::command::read_object(reader)?,
            offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecutionLayout {
    pub ranges: Vec<ResourceRange>,
    pub patches: Vec<AddressPatch>,
}

impl ExecutionLayout {
    pub fn push_range(&mut self, range: ResourceRange) {
        if !range.resource.is_none() && !self.ranges.contains(&range) {
            self.ranges.push(range);
        }
    }

    pub fn push_patch(&mut self, buffer: ObjectId, offset: u64) {
        if !buffer.is_none() {
            let patch = AddressPatch { buffer, offset };
            if !self.patches.contains(&patch) {
                self.patches.push(patch);
            }
        }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.ranges.len())?;
        for range in &self.ranges {
            range.encode(writer);
        }
        writer.count(self.patches.len())?;
        for patch in &self.patches {
            patch.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            ranges: get_vec(reader, ResourceRange::decode)?,
            patches: get_vec(reader, AddressPatch::decode)?,
        })
    }
}

pub fn put_execution_layout(writer: &mut Writer, layout: &ExecutionLayout) -> Result<()> {
    layout.encode(writer)
}

pub fn get_execution_layout(reader: &mut Reader<'_>) -> Result<ExecutionLayout> {
    ExecutionLayout::decode(reader)
}

pub fn put_cluster_build(writer: &mut Writer, build: &ClusterBuild) -> Result<()> {
    build.encode(writer)
}

pub fn get_cluster_build(reader: &mut Reader<'_>) -> Result<ClusterBuild> {
    ClusterBuild::decode(reader)
}

pub fn put_partitioned_build(writer: &mut Writer, build: &PartitionedBuild) -> Result<()> {
    build.encode(writer)
}

pub fn get_partitioned_build(reader: &mut Reader<'_>) -> Result<PartitionedBuild> {
    PartitionedBuild::decode(reader)
}

pub fn put_indirect_acceleration_layout(
    writer: &mut Writer,
    layout: &ExecutionLayout,
) -> Result<()> {
    layout.encode(writer)
}

pub fn get_indirect_acceleration_layout(reader: &mut Reader<'_>) -> Result<ExecutionLayout> {
    ExecutionLayout::decode(reader)
}

pub fn cluster_op_type_name(value: u32) -> &'static str {
    match value {
        CLUSTER_OP_MOVE_OBJECTS => "move objects",
        CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL => "build clusters bottom level",
        CLUSTER_OP_BUILD_TRIANGLE_CLUSTER => "build triangle cluster",
        CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE => "build triangle cluster template",
        CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER => "instantiate triangle cluster",
        CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES => "get cluster template indices",
        _ => "unknown",
    }
}

pub fn cluster_op_mode_name(value: u32) -> &'static str {
    match value {
        CLUSTER_OP_MODE_IMPLICIT_DESTINATIONS => "implicit destinations",
        CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS => "explicit destinations",
        CLUSTER_OP_MODE_COMPUTE_SIZES => "compute sizes",
        _ => "unknown",
    }
}
