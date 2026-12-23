use godray_core::binary::{Reader, Writer};

use super::address::{
    BufferAddress, BufferRange, BufferRangeStride, BufferStride, get_optional_buffer_address,
    get_optional_buffer_range, get_optional_buffer_range_stride, put_optional_buffer_address,
    put_optional_buffer_range, put_optional_buffer_range_stride,
};
use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrianglesGeometry {
    pub transform: Option<BufferAddress>,
    pub index_format: u32,
    pub vertex_format: u32,
    pub index_count: u32,
    pub vertex_count: u32,
    pub index_buffer: Option<BufferAddress>,
    pub vertex_buffer: Option<BufferStride>,
}

impl TrianglesGeometry {
    fn encode(&self, writer: &mut Writer) {
        put_optional_buffer_address(writer, self.transform);
        writer.u32(self.index_format);
        writer.u32(self.vertex_format);
        writer.u32(self.index_count);
        writer.u32(self.vertex_count);
        put_optional_buffer_address(writer, self.index_buffer);
        match self.vertex_buffer {
            Some(buffer) => {
                writer.bool(true);
                buffer.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            transform: get_optional_buffer_address(reader)?,
            index_format: reader.u32()?,
            vertex_format: reader.u32()?,
            index_count: reader.u32()?,
            vertex_count: reader.u32()?,
            index_buffer: get_optional_buffer_address(reader)?,
            vertex_buffer: if reader.bool()? {
                Some(BufferStride::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AabbGeometry {
    pub count: u64,
    pub aabbs: Option<BufferStride>,
}

impl AabbGeometry {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.count);
        match self.aabbs {
            Some(buffer) => {
                writer.bool(true);
                buffer.encode(writer);
            }
            None => writer.bool(false),
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            count: reader.u64()?,
            aabbs: if reader.bool()? {
                Some(BufferStride::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OmmHistogramEntry {
    pub count: u32,
    pub subdivision_level: u32,
    pub format: u32,
}

impl OmmHistogramEntry {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.count);
        writer.u32(self.subdivision_level);
        writer.u32(self.format);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            count: reader.u32()?,
            subdivision_level: reader.u32()?,
            format: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmmLinkage {
    pub index_buffer: Option<BufferStride>,
    pub index_format: u32,
    pub base_location: u32,
    pub array: Option<BufferAddress>,
}

impl OmmLinkage {
    fn encode(&self, writer: &mut Writer) {
        put_optional_buffer_stride(writer, self.index_buffer);
        writer.u32(self.index_format);
        writer.u32(self.base_location);
        put_optional_buffer_address(writer, self.array);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            index_buffer: get_optional_buffer_stride(reader)?,
            index_format: reader.u32()?,
            base_location: reader.u32()?,
            array: get_optional_buffer_address(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccelerationStructureGeometry {
    Triangles {
        flags: u32,
        triangles: TrianglesGeometry,
    },
    Aabbs {
        flags: u32,
        aabbs: AabbGeometry,
    },
    OmmTriangles {
        flags: u32,
        triangles: TrianglesGeometry,
        linkage: OmmLinkage,
    },
}

impl AccelerationStructureGeometry {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Triangles { flags, triangles } => {
                writer.u8(0);
                writer.u32(*flags);
                triangles.encode(writer);
            }
            Self::Aabbs { flags, aabbs } => {
                writer.u8(1);
                writer.u32(*flags);
                aabbs.encode(writer);
            }
            Self::OmmTriangles {
                flags,
                triangles,
                linkage,
            } => {
                writer.u8(2);
                writer.u32(*flags);
                triangles.encode(writer);
                linkage.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Triangles {
                flags: reader.u32()?,
                triangles: TrianglesGeometry::decode(reader)?,
            }),
            1 => Ok(Self::Aabbs {
                flags: reader.u32()?,
                aabbs: AabbGeometry::decode(reader)?,
            }),
            2 => Ok(Self::OmmTriangles {
                flags: reader.u32()?,
                triangles: TrianglesGeometry::decode(reader)?,
                linkage: OmmLinkage::decode(reader)?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d acceleration structure geometry",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccelerationStructureInputs {
    TopLevel {
        flags: u32,
        descs_layout: u32,
        num_descs: u32,
        instance_descs: Option<BufferAddress>,
    },
    BottomLevel {
        flags: u32,
        descs_layout: u32,
        geometries: Vec<AccelerationStructureGeometry>,
    },
    OpacityMicromapArray {
        flags: u32,
        histogram: Vec<OmmHistogramEntry>,
        input_buffer: Option<BufferAddress>,
        per_omm_descs: Option<BufferStride>,
    },
}

impl AccelerationStructureInputs {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::TopLevel {
                flags,
                descs_layout,
                num_descs,
                instance_descs,
            } => {
                writer.u8(0);
                writer.u32(*flags);
                writer.u32(*descs_layout);
                writer.u32(*num_descs);
                put_optional_buffer_address(writer, *instance_descs);
            }
            Self::BottomLevel {
                flags,
                descs_layout,
                geometries,
            } => {
                writer.u8(1);
                writer.u32(*flags);
                writer.u32(*descs_layout);
                writer.count(geometries.len())?;
                for geometry in geometries {
                    geometry.encode(writer);
                }
            }
            Self::OpacityMicromapArray {
                flags,
                histogram,
                input_buffer,
                per_omm_descs,
            } => {
                writer.u8(2);
                writer.u32(*flags);
                writer.count(histogram.len())?;
                for entry in histogram {
                    entry.encode(writer);
                }
                put_optional_buffer_address(writer, *input_buffer);
                put_optional_buffer_stride(writer, *per_omm_descs);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::TopLevel {
                flags: reader.u32()?,
                descs_layout: reader.u32()?,
                num_descs: reader.u32()?,
                instance_descs: get_optional_buffer_address(reader)?,
            }),
            1 => {
                let flags = reader.u32()?;
                let descs_layout = reader.u32()?;
                let count = reader.count()?;
                let mut geometries = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    geometries.push(AccelerationStructureGeometry::decode(reader)?);
                }
                Ok(Self::BottomLevel {
                    flags,
                    descs_layout,
                    geometries,
                })
            }
            2 => {
                let flags = reader.u32()?;
                let count = reader.count()?;
                let mut histogram = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    histogram.push(OmmHistogramEntry::decode(reader)?);
                }
                Ok(Self::OpacityMicromapArray {
                    flags,
                    histogram,
                    input_buffer: get_optional_buffer_address(reader)?,
                    per_omm_descs: get_optional_buffer_stride(reader)?,
                })
            }
            value => Err(Error::UnknownTag {
                kind: "direct3d acceleration structure inputs",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostbuildInfo {
    pub destination: BufferAddress,
    pub info_type: u32,
}

impl PostbuildInfo {
    pub fn encode(self, writer: &mut Writer) {
        self.destination.encode(writer);
        writer.u32(self.info_type);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: BufferAddress::decode(reader)?,
            info_type: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccelerationStructureBuild {
    pub destination: BufferAddress,
    pub inputs: AccelerationStructureInputs,
    pub source: Option<BufferAddress>,
    pub scratch: Option<BufferAddress>,
    pub postbuild: Vec<PostbuildInfo>,
}

impl AccelerationStructureBuild {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.destination.encode(writer);
        self.inputs.encode(writer)?;
        put_optional_buffer_address(writer, self.source);
        put_optional_buffer_address(writer, self.scratch);
        writer.count(self.postbuild.len())?;
        for info in &self.postbuild {
            info.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let destination = BufferAddress::decode(reader)?;
        let inputs = AccelerationStructureInputs::decode(reader)?;
        let source = get_optional_buffer_address(reader)?;
        let scratch = get_optional_buffer_address(reader)?;
        let count = reader.count()?;
        let mut postbuild = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            postbuild.push(PostbuildInfo::decode(reader)?);
        }
        Ok(Self {
            destination,
            inputs,
            source,
            scratch,
            postbuild,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccelerationStructureCopy {
    pub destination: BufferAddress,
    pub source: BufferAddress,
    pub mode: u32,
}

impl AccelerationStructureCopy {
    pub fn encode(&self, writer: &mut Writer) {
        self.destination.encode(writer);
        self.source.encode(writer);
        writer.u32(self.mode);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: BufferAddress::decode(reader)?,
            source: BufferAddress::decode(reader)?,
            mode: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccelerationStructureEmit {
    pub destination: BufferAddress,
    pub info_type: u32,
    pub sources: Vec<BufferAddress>,
}

impl AccelerationStructureEmit {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.destination.encode(writer);
        writer.u32(self.info_type);
        writer.count(self.sources.len())?;
        for source in &self.sources {
            source.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let destination = BufferAddress::decode(reader)?;
        let info_type = reader.u32()?;
        let count = reader.count()?;
        let mut sources = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            sources.push(BufferAddress::decode(reader)?);
        }
        Ok(Self {
            destination,
            info_type,
            sources,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchRaysDesc {
    pub ray_generation: Option<BufferRange>,
    pub miss: Option<BufferRangeStride>,
    pub hit_group: Option<BufferRangeStride>,
    pub callable: Option<BufferRangeStride>,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

impl DispatchRaysDesc {
    pub fn encode(&self, writer: &mut Writer) {
        put_optional_buffer_range(writer, self.ray_generation);
        put_optional_buffer_range_stride(writer, self.miss);
        put_optional_buffer_range_stride(writer, self.hit_group);
        put_optional_buffer_range_stride(writer, self.callable);
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.depth);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            ray_generation: get_optional_buffer_range(reader)?,
            miss: get_optional_buffer_range_stride(reader)?,
            hit_group: get_optional_buffer_range_stride(reader)?,
            callable: get_optional_buffer_range_stride(reader)?,
            width: reader.u32()?,
            height: reader.u32()?,
            depth: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtAsAccess {
    Read,
    Write,
    ReadWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtAsOperationPrebuildInfo {
    pub result_data_max_size_in_bytes: u64,
    pub scratch_data_size_in_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtAsClusterLimits {
    pub max_arg_count: u32,
    pub max_geometry_index_value: u32,
    pub max_unique_geometry_index_and_flags_count_per_cluster: u32,
    pub max_triangle_count_per_cluster: u32,
    pub max_unique_vertex_index_count_per_cluster: u32,
    pub max_total_triangle_count: u32,
    pub max_sum_of_unique_vertex_index_counts: u32,
    pub max_opacity_micromap_indices_per_cluster: u32,
}

impl RtAsClusterLimits {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.max_arg_count);
        writer.u32(self.max_geometry_index_value);
        writer.u32(self.max_unique_geometry_index_and_flags_count_per_cluster);
        writer.u32(self.max_triangle_count_per_cluster);
        writer.u32(self.max_unique_vertex_index_count_per_cluster);
        writer.u32(self.max_total_triangle_count);
        writer.u32(self.max_sum_of_unique_vertex_index_counts);
        writer.u32(self.max_opacity_micromap_indices_per_cluster);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            max_arg_count: reader.u32()?,
            max_geometry_index_value: reader.u32()?,
            max_unique_geometry_index_and_flags_count_per_cluster: reader.u32()?,
            max_triangle_count_per_cluster: reader.u32()?,
            max_unique_vertex_index_count_per_cluster: reader.u32()?,
            max_total_triangle_count: reader.u32()?,
            max_sum_of_unique_vertex_index_counts: reader.u32()?,
            max_opacity_micromap_indices_per_cluster: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtAsBatchedOperationData {
    pub address_resolution_flags: u32,
    pub batch_result_data: Option<BufferAddress>,
    pub batch_scratch_data: Option<BufferAddress>,
    pub result_address_array: Option<BufferStride>,
    pub result_size_array: Option<BufferStride>,
    pub indirect_argument_array: Option<BufferStride>,
    pub indirect_argument_array_size: Option<BufferAddress>,
    pub tools_info: Option<BufferAddress>,
}

impl RtAsBatchedOperationData {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.address_resolution_flags);
        put_optional_buffer_address(writer, self.batch_result_data);
        put_optional_buffer_address(writer, self.batch_scratch_data);
        put_optional_buffer_stride(writer, self.result_address_array);
        put_optional_buffer_stride(writer, self.result_size_array);
        put_optional_buffer_stride(writer, self.indirect_argument_array);
        put_optional_buffer_address(writer, self.indirect_argument_array_size);
        put_optional_buffer_address(writer, self.tools_info);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            address_resolution_flags: reader.u32()?,
            batch_result_data: get_optional_buffer_address(reader)?,
            batch_scratch_data: get_optional_buffer_address(reader)?,
            result_address_array: get_optional_buffer_stride(reader)?,
            result_size_array: get_optional_buffer_stride(reader)?,
            indirect_argument_array: get_optional_buffer_stride(reader)?,
            indirect_argument_array_size: get_optional_buffer_address(reader)?,
            tools_info: get_optional_buffer_address(reader)?,
        })
    }

    fn addresses(&self) -> Vec<(BufferAddress, RtAsAccess)> {
        let mut out = Vec::new();
        if let Some(address) = self.batch_result_data {
            out.push((address, RtAsAccess::Write));
        }
        if let Some(address) = self.batch_scratch_data {
            out.push((address, RtAsAccess::ReadWrite));
        }
        if let Some(buffer) = self.result_address_array {
            out.push((buffer.address, RtAsAccess::ReadWrite));
        }
        if let Some(buffer) = self.result_size_array {
            out.push((buffer.address, RtAsAccess::ReadWrite));
        }
        if let Some(buffer) = self.indirect_argument_array {
            out.push((buffer.address, RtAsAccess::Read));
        }
        if let Some(address) = self.indirect_argument_array_size {
            out.push((address, RtAsAccess::Read));
        }
        if let Some(address) = self.tools_info {
            out.push((address, RtAsAccess::Write));
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtAsPartitionedTlasOperationData {
    pub source: Option<BufferAddress>,
    pub destination: Option<BufferAddress>,
    pub scratch: Option<BufferAddress>,
    pub indirect_operation_count: Option<BufferAddress>,
    pub indirect_operations: Option<BufferAddress>,
}

impl RtAsPartitionedTlasOperationData {
    fn encode(&self, writer: &mut Writer) {
        put_optional_buffer_address(writer, self.source);
        put_optional_buffer_address(writer, self.destination);
        put_optional_buffer_address(writer, self.scratch);
        put_optional_buffer_address(writer, self.indirect_operation_count);
        put_optional_buffer_address(writer, self.indirect_operations);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            source: get_optional_buffer_address(reader)?,
            destination: get_optional_buffer_address(reader)?,
            scratch: get_optional_buffer_address(reader)?,
            indirect_operation_count: get_optional_buffer_address(reader)?,
            indirect_operations: get_optional_buffer_address(reader)?,
        })
    }

    fn addresses(&self) -> Vec<(BufferAddress, RtAsAccess)> {
        let mut out = Vec::new();
        if let Some(address) = self.source {
            out.push((address, RtAsAccess::Read));
        }
        if let Some(address) = self.destination {
            out.push((address, RtAsAccess::Write));
        }
        if let Some(address) = self.scratch {
            out.push((address, RtAsAccess::ReadWrite));
        }
        if let Some(address) = self.indirect_operation_count {
            out.push((address, RtAsAccess::Read));
        }
        if let Some(address) = self.indirect_operations {
            out.push((address, RtAsAccess::Read));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RtAsOperationInputs {
    MoveClusterObjects {
        flags: u32,
        max_arg_count: u32,
        mode: u32,
        move_type: u32,
        max_bytes_moved: u64,
    },
    BuildBlasFromClas {
        flags: u32,
        max_arg_count: u32,
        mode: u32,
        max_total_clas_count: u32,
        max_clas_count_per_arg: u32,
    },
    BuildClasFromTriangles {
        cluster_limits: RtAsClusterLimits,
        flags: u32,
        mode: u32,
        vertex_format: u32,
        index_format: u32,
        geometry_index_and_flags_index_format: u32,
        opacity_micromap_index_format: u32,
        position_parameter: u32,
    },
    BuildClusterTemplatesFromTriangles {
        cluster_limits: RtAsClusterLimits,
        flags: u32,
        mode: u32,
        vertex_hint_format: u32,
        vertex_instantiation_format: u32,
        index_format: u32,
        geometry_index_and_flags_index_format: u32,
        opacity_micromap_index_format: u32,
    },
    InstantiateClusterTemplates {
        cluster_limits: RtAsClusterLimits,
        flags: u32,
        mode: u32,
        vertex_source_format: u32,
    },
    PartitionedTlas {
        flags: u32,
        instance_count: u32,
        max_instance_per_partition_count: u32,
        partition_count: u32,
        max_instance_in_global_partition_count: u32,
    },
}

impl RtAsOperationInputs {
    pub const fn operation_type(&self) -> u32 {
        match self {
            Self::MoveClusterObjects { .. } => 0,
            Self::BuildBlasFromClas { .. } => 1,
            Self::BuildClasFromTriangles { .. } => 2,
            Self::BuildClusterTemplatesFromTriangles { .. } => 3,
            Self::InstantiateClusterTemplates { .. } => 4,
            Self::PartitionedTlas { .. } => 8,
        }
    }

    pub const fn uses_partitioned_tlas_data(&self) -> bool {
        matches!(self, Self::PartitionedTlas { .. })
    }

    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::MoveClusterObjects {
                flags,
                max_arg_count,
                mode,
                move_type,
                max_bytes_moved,
            } => {
                writer.u8(0);
                writer.u32(*flags);
                writer.u32(*max_arg_count);
                writer.u32(*mode);
                writer.u32(*move_type);
                writer.u64(*max_bytes_moved);
            }
            Self::BuildBlasFromClas {
                flags,
                max_arg_count,
                mode,
                max_total_clas_count,
                max_clas_count_per_arg,
            } => {
                writer.u8(1);
                writer.u32(*flags);
                writer.u32(*max_arg_count);
                writer.u32(*mode);
                writer.u32(*max_total_clas_count);
                writer.u32(*max_clas_count_per_arg);
            }
            Self::BuildClasFromTriangles {
                cluster_limits,
                flags,
                mode,
                vertex_format,
                index_format,
                geometry_index_and_flags_index_format,
                opacity_micromap_index_format,
                position_parameter,
            } => {
                writer.u8(2);
                cluster_limits.encode(writer);
                writer.u32(*flags);
                writer.u32(*mode);
                writer.u32(*vertex_format);
                writer.u32(*index_format);
                writer.u32(*geometry_index_and_flags_index_format);
                writer.u32(*opacity_micromap_index_format);
                writer.u32(*position_parameter);
            }
            Self::BuildClusterTemplatesFromTriangles {
                cluster_limits,
                flags,
                mode,
                vertex_hint_format,
                vertex_instantiation_format,
                index_format,
                geometry_index_and_flags_index_format,
                opacity_micromap_index_format,
            } => {
                writer.u8(3);
                cluster_limits.encode(writer);
                writer.u32(*flags);
                writer.u32(*mode);
                writer.u32(*vertex_hint_format);
                writer.u32(*vertex_instantiation_format);
                writer.u32(*index_format);
                writer.u32(*geometry_index_and_flags_index_format);
                writer.u32(*opacity_micromap_index_format);
            }
            Self::InstantiateClusterTemplates {
                cluster_limits,
                flags,
                mode,
                vertex_source_format,
            } => {
                writer.u8(4);
                cluster_limits.encode(writer);
                writer.u32(*flags);
                writer.u32(*mode);
                writer.u32(*vertex_source_format);
            }
            Self::PartitionedTlas {
                flags,
                instance_count,
                max_instance_per_partition_count,
                partition_count,
                max_instance_in_global_partition_count,
            } => {
                writer.u8(5);
                writer.u32(*flags);
                writer.u32(*instance_count);
                writer.u32(*max_instance_per_partition_count);
                writer.u32(*partition_count);
                writer.u32(*max_instance_in_global_partition_count);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::MoveClusterObjects {
                flags: reader.u32()?,
                max_arg_count: reader.u32()?,
                mode: reader.u32()?,
                move_type: reader.u32()?,
                max_bytes_moved: reader.u64()?,
            }),
            1 => Ok(Self::BuildBlasFromClas {
                flags: reader.u32()?,
                max_arg_count: reader.u32()?,
                mode: reader.u32()?,
                max_total_clas_count: reader.u32()?,
                max_clas_count_per_arg: reader.u32()?,
            }),
            2 => Ok(Self::BuildClasFromTriangles {
                cluster_limits: RtAsClusterLimits::decode(reader)?,
                flags: reader.u32()?,
                mode: reader.u32()?,
                vertex_format: reader.u32()?,
                index_format: reader.u32()?,
                geometry_index_and_flags_index_format: reader.u32()?,
                opacity_micromap_index_format: reader.u32()?,
                position_parameter: reader.u32()?,
            }),
            3 => Ok(Self::BuildClusterTemplatesFromTriangles {
                cluster_limits: RtAsClusterLimits::decode(reader)?,
                flags: reader.u32()?,
                mode: reader.u32()?,
                vertex_hint_format: reader.u32()?,
                vertex_instantiation_format: reader.u32()?,
                index_format: reader.u32()?,
                geometry_index_and_flags_index_format: reader.u32()?,
                opacity_micromap_index_format: reader.u32()?,
            }),
            4 => Ok(Self::InstantiateClusterTemplates {
                cluster_limits: RtAsClusterLimits::decode(reader)?,
                flags: reader.u32()?,
                mode: reader.u32()?,
                vertex_source_format: reader.u32()?,
            }),
            5 => Ok(Self::PartitionedTlas {
                flags: reader.u32()?,
                instance_count: reader.u32()?,
                max_instance_per_partition_count: reader.u32()?,
                partition_count: reader.u32()?,
                max_instance_in_global_partition_count: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d rtas operation inputs",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RtAsOperationData {
    Batched(RtAsBatchedOperationData),
    PartitionedTlas(RtAsPartitionedTlasOperationData),
}

impl RtAsOperationData {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Batched(data) => {
                writer.u8(0);
                data.encode(writer);
            }
            Self::PartitionedTlas(data) => {
                writer.u8(1);
                data.encode(writer);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Batched(RtAsBatchedOperationData::decode(reader)?)),
            1 => Ok(Self::PartitionedTlas(
                RtAsPartitionedTlasOperationData::decode(reader)?,
            )),
            value => Err(Error::UnknownTag {
                kind: "direct3d rtas operation data",
                value: u32::from(value),
            }),
        }
    }

    fn addresses(&self) -> Vec<(BufferAddress, RtAsAccess)> {
        match self {
            Self::Batched(data) => data.addresses(),
            Self::PartitionedTlas(data) => data.addresses(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RtAsOperationDesc {
    pub inputs: RtAsOperationInputs,
    pub data: RtAsOperationData,
}

impl RtAsOperationDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        if self.inputs.uses_partitioned_tlas_data()
            != matches!(self.data, RtAsOperationData::PartitionedTlas(_))
        {
            return Err(Error::UnknownTag {
                kind: "direct3d rtas operation data kind",
                value: self.inputs.operation_type(),
            });
        }
        self.inputs.encode(writer);
        self.data.encode(writer);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let inputs = RtAsOperationInputs::decode(reader)?;
        let data = RtAsOperationData::decode(reader)?;
        if inputs.uses_partitioned_tlas_data()
            != matches!(data, RtAsOperationData::PartitionedTlas(_))
        {
            return Err(Error::UnknownTag {
                kind: "direct3d rtas operation data kind",
                value: inputs.operation_type(),
            });
        }
        Ok(Self { inputs, data })
    }

    pub fn addresses(&self) -> Vec<(BufferAddress, RtAsAccess)> {
        self.data.addresses()
    }
}

fn put_optional_buffer_stride(writer: &mut Writer, value: Option<BufferStride>) {
    match value {
        Some(stride) => {
            writer.bool(true);
            stride.encode(writer);
        }
        None => writer.bool(false),
    }
}

fn get_optional_buffer_stride(reader: &mut Reader<'_>) -> Result<Option<BufferStride>> {
    Ok(if reader.bool()? {
        Some(BufferStride::decode(reader)?)
    } else {
        None
    })
}
