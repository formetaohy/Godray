use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::acceleration::Error as AccelerationError;
use crate::acceleration::{
    AabbGeometryInput, AddressRange, BufferSlice, BufferStride, Contents,
    DenseGeometryFormatTrianglesGeometryInput, ExplicitInstance, GeometryInput, IndexBuffer,
    IndexFormat, Input, InstanceLayout, InstancesInput, LinearSweptSpheresGeometryInput,
    OmmLinkage, Scene, SpheresGeometryInput, StructureInput, StructureKey, StructureKind,
    TransformLayout, TriangleGeometryInput,
};
use lampas_core::ObjectId;
use lampas_frame::{Capture, Frame};
use lampas_image::PixelFormat;
use lampas_model::vulkan::acceleration::{
    ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR, ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR,
    ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX, ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR,
    ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR, CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL,
    CLUSTER_OP_BUILD_TRIANGLE_CLUSTER, CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE,
    CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES, CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER,
    CLUSTER_OP_MODE_COMPUTE_SIZES, CLUSTER_OP_MOVE_OBJECTS,
};
use lampas_model::vulkan::{
    AccelerationStructureBuild, BufferSlice as VulkanSlice, BuildGeometry, BuildRanges,
    ClusterBuild, ClusterInput, Command, MicromapBuild, MicromapGeometry, Object, PartitionedBuild,
};

use crate::adapter::Error;
use crate::adapter::acceleration::Selection;

const INDEX_TYPE_UINT16: u32 = 0;
const INDEX_TYPE_UINT32: u32 = 1;
const INDEX_TYPE_NONE: u32 = 1_000_165_000;
const INDEX_TYPE_UINT8: u32 = 1_000_265_000;

struct FrameContents<'a> {
    capture: &'a Capture,
    frame: u32,
}

impl Contents for FrameContents<'_> {
    fn buffer(&self, buffer: ObjectId) -> Option<&[u8]> {
        let snapshot = self
            .capture
            .resource_content(self.frame, buffer)?
            .preferred()?;
        match &snapshot.content {
            lampas_model::vulkan::Content::Buffer { data, .. } => Some(data),
            _ => None,
        }
    }
}

impl FrameContents<'_> {
    fn region(&self, buffer: ObjectId, offset: u64, size: u64) -> Result<&[u8], Error> {
        let data = self
            .buffer(buffer)
            .ok_or({ acceleration_error(AccelerationError::MissingBufferContent { buffer }) })?;
        let end = offset
            .checked_add(size)
            .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?;
        let len = data.len() as u64;
        if end > len {
            return Err(acceleration_error(AccelerationError::BufferOverrun {
                buffer,
                offset,
                size,
                len,
            }));
        }
        Ok(&data[offset as usize..end as usize])
    }

    fn u32(&self, buffer: ObjectId, offset: u64) -> Result<u32, Error> {
        let bytes = self.region(buffer, offset, 4)?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
    }
}

fn acceleration_error(error: AccelerationError) -> Error {
    Error::AccelerationQuery(error)
}

fn index_format(format: u32) -> Result<IndexFormat, Error> {
    match format {
        INDEX_TYPE_UINT8 => Ok(IndexFormat::U8),
        INDEX_TYPE_UINT16 => Ok(IndexFormat::U16),
        INDEX_TYPE_UINT32 => Ok(IndexFormat::U32),
        other => Err(acceleration_error(
            crate::acceleration::Error::UnsupportedIndexFormat { format: other },
        )),
    }
}

fn buffer_slice(slice: VulkanSlice) -> BufferSlice {
    BufferSlice {
        buffer: slice.buffer,
        offset: slice.offset,
    }
}

fn omm_linkage(micromap: &MicromapGeometry) -> Result<OmmLinkage, Error> {
    let index = if micromap.index_type == INDEX_TYPE_NONE {
        None
    } else {
        micromap
            .index_buffer
            .filter(|slice| !slice.buffer.is_none())
            .map(|slice| -> Result<IndexBuffer, Error> {
                Ok(IndexBuffer {
                    slice: buffer_slice(slice),
                    format: index_format(micromap.index_type)?,
                    stride: 0,
                })
            })
            .transpose()?
    };
    Ok(OmmLinkage {
        index,
        index_format: micromap.index_type,
        base_location: micromap.base_triangle,
        array: (!micromap.micromap.is_none()).then_some(BufferSlice {
            buffer: micromap.micromap,
            offset: 0,
        }),
    })
}

struct Range {
    primitive_count: u32,
    primitive_offset: u32,
    first_vertex: u32,
    transform_offset: u32,
    indirect: bool,
}

fn build_range(build: &AccelerationStructureBuild, index: usize) -> Result<Range, Error> {
    let geometries = build.geometries.len();
    match &build.ranges {
        BuildRanges::Direct(ranges) => {
            if ranges.len() != geometries {
                return Err(acceleration_error(
                    crate::acceleration::Error::GeometryRangeCount {
                        id: build.destination,
                        offset: 0,
                        geometries,
                        ranges: ranges.len(),
                    },
                ));
            }
            let range = &ranges[index];
            Ok(Range {
                primitive_count: range.primitive_count,
                primitive_offset: range.primitive_offset,
                first_vertex: range.first_vertex,
                transform_offset: range.transform_offset,
                indirect: false,
            })
        }
        BuildRanges::Indirect {
            max_primitive_counts,
            ..
        } => {
            if max_primitive_counts.len() != geometries {
                return Err(acceleration_error(
                    crate::acceleration::Error::GeometryRangeCount {
                        id: build.destination,
                        offset: 0,
                        geometries,
                        ranges: max_primitive_counts.len(),
                    },
                ));
            }
            Ok(Range {
                primitive_count: max_primitive_counts[index],
                primitive_offset: 0,
                first_vertex: 0,
                transform_offset: 0,
                indirect: true,
            })
        }
    }
}

fn kind_of_raw(raw: u32) -> Option<StructureKind> {
    match raw {
        ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR => Some(StructureKind::TopLevel),
        ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX => Some(StructureKind::MidLevel),
        ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR => Some(StructureKind::BottomLevel),
        ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR => Some(StructureKind::OpacityMicromap),
        _ => None,
    }
}

fn structure_kind(capture: &Capture, build: &AccelerationStructureBuild) -> StructureKind {
    if build.ty != ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR
        && let Some(kind) = kind_of_raw(build.ty)
    {
        return kind;
    }
    if let Some(entry) = capture.objects.get(build.destination)
        && let Object::AccelerationStructure(structure) = &entry.object
        && let Some(kind) = kind_of_raw(structure.kind)
    {
        return kind;
    }
    if build
        .geometries
        .iter()
        .any(|geometry| matches!(geometry, BuildGeometry::Instances { .. }))
    {
        StructureKind::TopLevel
    } else {
        StructureKind::BottomLevel
    }
}

fn structure_input(
    capture: &Capture,
    event: u32,
    build: &AccelerationStructureBuild,
) -> Result<StructureInput, Error> {
    let key = StructureKey {
        id: build.destination,
        offset: 0,
    };
    let kind = structure_kind(capture, build);
    let mut geometries = Vec::new();
    let mut instances = None;
    for (index, geometry) in build.geometries.iter().enumerate() {
        if let BuildGeometry::DenseGeometryFormatTriangles {
            flags,
            compressed_data,
            data_size,
            num_triangles,
            num_vertices,
            max_primitive_index,
            max_geometry_index,
            format,
        } = geometry
            && kind == StructureKind::BottomLevel
        {
            geometries.push(GeometryInput::DenseGeometryFormatTriangles(
                DenseGeometryFormatTrianglesGeometryInput {
                    flags: *flags,
                    compressed_data: buffer_slice(*compressed_data),
                    data_size: *data_size,
                    num_triangles: *num_triangles,
                    num_vertices: *num_vertices,
                    max_primitive_index: *max_primitive_index,
                    max_geometry_index: *max_geometry_index,
                    format: *format,
                },
            ));
            continue;
        }
        let range = build_range(build, index)?;
        match geometry {
            BuildGeometry::Triangles {
                flags,
                vertex,
                vertex_format,
                vertex_stride,
                index: index_buffer,
                index_type,
                transform,
                micromap,
                max_vertex: _,
            } if kind == StructureKind::BottomLevel => {
                let format = PixelFormat::from_vulkan_code(*vertex_format).ok_or({
                    acceleration_error(crate::acceleration::Error::UnknownVertexFormat {
                        format: *vertex_format,
                    })
                })?;
                let index = if *index_type == INDEX_TYPE_NONE {
                    None
                } else {
                    let format = index_format(*index_type)?;
                    let index_slice = index_buffer.ok_or({
                        acceleration_error(crate::acceleration::Error::MissingIndexBuffer {
                            id: key.id,
                            offset: key.offset,
                            geometry: index,
                        })
                    })?;
                    if index_slice.buffer.is_none() {
                        return Err(acceleration_error(
                            crate::acceleration::Error::MissingIndexBuffer {
                                id: key.id,
                                offset: key.offset,
                                geometry: index,
                            },
                        ));
                    }
                    Some(IndexBuffer {
                        slice: buffer_slice(index_slice),
                        format,
                        stride: 0,
                    })
                };
                let triangles = TriangleGeometryInput {
                    flags: *flags,
                    vertices: if vertex.buffer.is_none() {
                        Vec::new()
                    } else {
                        vec![BufferStride {
                            buffer: vertex.buffer,
                            offset: vertex.offset,
                            stride: *vertex_stride,
                        }]
                    },
                    vertex_format: format,
                    index,
                    transform: transform.map(buffer_slice),
                    transform_layout: TransformLayout::RowMajor,
                    primitive_count: range.primitive_count,
                    primitive_offset: range.primitive_offset,
                    first_vertex: range.first_vertex,
                    transform_offset: range.transform_offset,
                    indirect: range.indirect,
                };
                geometries.push(match micromap {
                    Some(micromap) => GeometryInput::OmmTriangles {
                        triangles,
                        omm: omm_linkage(micromap)?,
                    },
                    None => GeometryInput::Triangles(triangles),
                });
            }
            BuildGeometry::Aabbs {
                flags,
                aabbs,
                stride,
            } if kind == StructureKind::BottomLevel => {
                geometries.push(GeometryInput::Aabbs(AabbGeometryInput {
                    flags: *flags,
                    aabbs: if aabbs.buffer.is_none() {
                        Vec::new()
                    } else {
                        vec![BufferStride {
                            buffer: aabbs.buffer,
                            offset: aabbs.offset,
                            stride: *stride,
                        }]
                    },
                    primitive_count: u64::from(range.primitive_count),
                    primitive_offset: range.primitive_offset,
                    indirect: range.indirect,
                }));
            }
            BuildGeometry::Spheres {
                flags,
                vertex,
                vertex_format,
                vertex_stride,
                radius,
                radius_format,
                radius_stride,
                index: index_buffer,
                index_type,
                index_stride,
            } if kind == StructureKind::BottomLevel => {
                let vertex_format = PixelFormat::from_vulkan_code(*vertex_format).ok_or({
                    acceleration_error(crate::acceleration::Error::UnknownVertexFormat {
                        format: *vertex_format,
                    })
                })?;
                let radius_format = PixelFormat::from_vulkan_code(*radius_format).ok_or({
                    acceleration_error(crate::acceleration::Error::UnknownRadiusFormat {
                        format: *radius_format,
                    })
                })?;
                let index = if *index_type == INDEX_TYPE_NONE {
                    None
                } else {
                    let format = index_format(*index_type)?;
                    let index_slice = index_buffer.ok_or({
                        acceleration_error(crate::acceleration::Error::MissingIndexBuffer {
                            id: key.id,
                            offset: key.offset,
                            geometry: index,
                        })
                    })?;
                    if index_slice.buffer.is_none() {
                        return Err(acceleration_error(
                            crate::acceleration::Error::MissingIndexBuffer {
                                id: key.id,
                                offset: key.offset,
                                geometry: index,
                            },
                        ));
                    }
                    Some(IndexBuffer {
                        slice: buffer_slice(index_slice),
                        format,
                        stride: 0,
                    })
                };
                geometries.push(GeometryInput::Spheres(SpheresGeometryInput {
                    flags: *flags,
                    vertices: BufferStride {
                        buffer: vertex.buffer,
                        offset: vertex.offset,
                        stride: *vertex_stride,
                    },
                    vertex_format,
                    radius: BufferStride {
                        buffer: radius.buffer,
                        offset: radius.offset,
                        stride: *radius_stride,
                    },
                    radius_format,
                    index,
                    index_stride: *index_stride,
                    primitive_count: range.primitive_count,
                    primitive_offset: range.primitive_offset,
                    first_vertex: range.first_vertex,
                    indirect: range.indirect,
                }));
            }
            BuildGeometry::LinearSweptSpheres {
                flags,
                vertex,
                vertex_format,
                vertex_stride,
                radius,
                radius_format,
                radius_stride,
                index: index_buffer,
                index_type,
                index_stride,
                indexing_mode,
                end_caps_mode,
            } if kind == StructureKind::BottomLevel => {
                let vertex_format = PixelFormat::from_vulkan_code(*vertex_format).ok_or({
                    acceleration_error(crate::acceleration::Error::UnknownVertexFormat {
                        format: *vertex_format,
                    })
                })?;
                let radius_format = PixelFormat::from_vulkan_code(*radius_format).ok_or({
                    acceleration_error(crate::acceleration::Error::UnknownRadiusFormat {
                        format: *radius_format,
                    })
                })?;
                let index = if *index_type == INDEX_TYPE_NONE {
                    None
                } else {
                    let format = index_format(*index_type)?;
                    let index_slice = index_buffer.ok_or({
                        acceleration_error(crate::acceleration::Error::MissingIndexBuffer {
                            id: key.id,
                            offset: key.offset,
                            geometry: index,
                        })
                    })?;
                    if index_slice.buffer.is_none() {
                        return Err(acceleration_error(
                            crate::acceleration::Error::MissingIndexBuffer {
                                id: key.id,
                                offset: key.offset,
                                geometry: index,
                            },
                        ));
                    }
                    Some(IndexBuffer {
                        slice: buffer_slice(index_slice),
                        format,
                        stride: 0,
                    })
                };
                geometries.push(GeometryInput::LinearSweptSpheres(
                    LinearSweptSpheresGeometryInput {
                        flags: *flags,
                        vertices: BufferStride {
                            buffer: vertex.buffer,
                            offset: vertex.offset,
                            stride: *vertex_stride,
                        },
                        vertex_format,
                        radius: BufferStride {
                            buffer: radius.buffer,
                            offset: radius.offset,
                            stride: *radius_stride,
                        },
                        radius_format,
                        index,
                        index_stride: *index_stride,
                        indexing_mode: *indexing_mode,
                        end_caps_mode: *end_caps_mode,
                        primitive_count: range.primitive_count,
                        primitive_offset: range.primitive_offset,
                        first_vertex: range.first_vertex,
                        indirect: range.indirect,
                    },
                ));
            }
            BuildGeometry::Instances {
                instances: instance_slice,
                array_of_pointers,
                ..
            } => {
                instances = Some(InstancesInput {
                    data: buffer_slice(*instance_slice),
                    count: range.primitive_count,
                    primitive_offset: range.primitive_offset,
                    layout: if *array_of_pointers {
                        InstanceLayout::ArrayOfPointers
                    } else {
                        InstanceLayout::Vulkan
                    },
                    motion: None,
                    indirect: range.indirect,
                });
            }
            _ => {}
        }
    }
    Ok(StructureInput {
        event,
        key,
        kind,
        flags: build.flags,
        geometries,
        instances,
        source: build.source.map(|id| StructureKey { id, offset: 0 }),
    })
}

fn collect_batches<T: Clone>(
    capture: &Capture,
    frame: &Frame,
    label_prefix: &str,
    extract: impl Fn(&Command) -> Option<Vec<T>>,
) -> Result<BTreeMap<(u32, u32), Vec<T>>, Error> {
    let mut wanted: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for event in &frame.events {
        if !event.label.starts_with(label_prefix) {
            continue;
        }
        let Some((recording, index)) = event.command else {
            continue;
        };
        wanted.entry(recording).or_default().insert(index);
    }
    if wanted.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut batches = BTreeMap::new();
    for (recording, indices) in wanted {
        let max = indices.iter().next_back().copied().unwrap_or(0);
        let mut stream = capture.command_stream(recording)?;
        let mut index = 0u32;
        while let Some(command) = stream.next_command() {
            let command = command?;
            if indices.contains(&index)
                && let Some(batch) = extract(&command)
            {
                batches.insert((recording, index), batch);
            }
            if index >= max {
                break;
            }
            index += 1;
        }
    }
    Ok(batches)
}

fn event_builds(
    capture: &Capture,
    frame: &Frame,
) -> Result<BTreeMap<(u32, u32), Vec<AccelerationStructureBuild>>, Error> {
    collect_batches(
        capture,
        frame,
        "BuildAccelerationStructures(",
        |command| match command {
            Command::BuildAccelerationStructures { builds } => Some(builds.clone()),
            _ => None,
        },
    )
}

fn event_micromaps(
    capture: &Capture,
    frame: &Frame,
) -> Result<BTreeMap<(u32, u32), Vec<MicromapBuild>>, Error> {
    collect_batches(capture, frame, "BuildMicromaps(", |command| match command {
        Command::BuildMicromaps { builds } => Some(builds.clone()),
        _ => None,
    })
}

fn micromap_structure_input(event: u32, build: &MicromapBuild) -> StructureInput {
    StructureInput {
        event,
        key: StructureKey {
            id: build.destination,
            offset: 0,
        },
        kind: StructureKind::OpacityMicromap,
        flags: build.flags,
        geometries: Vec::new(),
        instances: None,
        source: None,
    }
}

fn invalid_structure(key: StructureKey, message: impl Into<String>) -> Error {
    acceleration_error(AccelerationError::InvalidStructure {
        id: key.id,
        offset: key.offset,
        message: message.into(),
    })
}

fn slice_at_address(capture: &Capture, address: u64) -> Option<BufferSlice> {
    if address == 0 {
        return None;
    }
    for (&buffer, &base) in &capture.buffer_addresses {
        let Some(entry) = capture.objects.get(buffer) else {
            continue;
        };
        let Object::Buffer(record) = &entry.object else {
            continue;
        };
        if address >= base && address - base < record.size {
            return Some(BufferSlice {
                buffer,
                offset: address - base,
            });
        }
    }
    None
}

fn structure_key_at_address(capture: &Capture, address: u64) -> Option<StructureKey> {
    if let Some(slice) = slice_at_address(capture, address) {
        return Some(StructureKey {
            id: slice.buffer,
            offset: slice.offset,
        });
    }
    for entry in capture.objects.iter() {
        if let Object::AccelerationStructure(structure) = &entry.object {
            let reference = structure
                .nv
                .as_ref()
                .map_or(structure.device_address, |nv| nv.handle);
            if reference == address {
                return Some(StructureKey {
                    id: entry.id,
                    offset: 0,
                });
            }
        }
    }
    None
}

fn le_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("two bytes"))
}

fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
}

fn le_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("eight bytes"))
}

fn le_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
}

fn event_clusters(
    capture: &Capture,
    frame: &Frame,
) -> Result<BTreeMap<(u32, u32), Vec<ClusterBuild>>, Error> {
    collect_batches(
        capture,
        frame,
        "BuildClusterAccelerationStructure(",
        |command| match command {
            Command::BuildClusterAccelerationStructure { build } => Some(vec![build.clone()]),
            _ => None,
        },
    )
}

fn event_partitions(
    capture: &Capture,
    frame: &Frame,
) -> Result<BTreeMap<(u32, u32), Vec<PartitionedBuild>>, Error> {
    collect_batches(
        capture,
        frame,
        "BuildPartitionedAccelerationStructures(",
        |command| match command {
            Command::BuildPartitionedAccelerationStructures { build } => Some(vec![build.clone()]),
            _ => None,
        },
    )
}

fn cluster_build_count(contents: &FrameContents<'_>, build: &ClusterBuild) -> Result<u32, Error> {
    let count = match build.src_infos_count {
        Some(slice) => {
            if slice.buffer.is_none() {
                return Err(acceleration_error(AccelerationError::InvalidStructure {
                    id: ObjectId::NONE,
                    offset: slice.offset,
                    message: "cluster acceleration structure srcInfosCount has no buffer"
                        .to_owned(),
                }));
            }
            contents.u32(slice.buffer, slice.offset)?
        }
        None => build.max_acceleration_structure_count,
    };
    Ok(count.min(build.max_acceleration_structure_count))
}

fn cluster_entry<'a>(
    contents: &'a FrameContents<'_>,
    build: &ClusterBuild,
    index: u32,
    entry_size: u64,
) -> Result<&'a [u8], Error> {
    if build.src_infos.buffer.is_none() {
        return Err(acceleration_error(AccelerationError::InvalidStructure {
            id: ObjectId::NONE,
            offset: build.src_infos.offset,
            message: "cluster acceleration structure srcInfos array has no buffer".to_owned(),
        }));
    }
    let stride = if build.src_infos.stride == 0 {
        entry_size
    } else {
        build.src_infos.stride
    };
    if stride < entry_size {
        return Err(acceleration_error(AccelerationError::InvalidStructure {
            id: build.src_infos.buffer,
            offset: build.src_infos.offset,
            message: format!(
                "cluster srcInfos stride {stride} is smaller than its {entry_size}-byte entry"
            ),
        }));
    }
    let offset = build
        .src_infos
        .offset
        .checked_add(
            u64::from(index)
                .checked_mul(stride)
                .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?,
        )
        .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?;
    contents.region(build.src_infos.buffer, offset, entry_size)
}

fn cluster_destination(
    capture: &Capture,
    contents: &FrameContents<'_>,
    build: &ClusterBuild,
    index: u32,
) -> Result<Option<StructureKey>, Error> {
    if build.dst_addresses.buffer.is_none() {
        return Ok(None);
    }
    let stride = if build.dst_addresses.stride == 0 {
        8
    } else {
        build.dst_addresses.stride
    };
    if stride < 8 {
        return Err(acceleration_error(AccelerationError::InvalidStructure {
            id: build.dst_addresses.buffer,
            offset: build.dst_addresses.offset,
            message: format!("cluster destination address stride {stride} is smaller than 8 bytes"),
        }));
    }
    let offset = build
        .dst_addresses
        .offset
        .checked_add(
            u64::from(index)
                .checked_mul(stride)
                .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?,
        )
        .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?;
    let bytes = contents.region(build.dst_addresses.buffer, offset, 8)?;
    let address = u64::from_le_bytes(bytes.try_into().expect("eight bytes"));
    if address == 0 {
        return Ok(None);
    }
    let slice = slice_at_address(capture, address).ok_or(acceleration_error(
        AccelerationError::UnresolvedPointer { address },
    ))?;
    Ok(Some(StructureKey {
        id: slice.buffer,
        offset: slice.offset,
    }))
}

struct ClusterTriangleSource {
    triangle_count: u32,
    vertex_count: u32,
    index_type: u32,
    geometry_flags: u32,
    index_stride: u64,
    vertex_stride: u64,
    index_buffer: u64,
    vertex_buffer: u64,
}

fn parse_cluster_triangle(entry: &[u8]) -> ClusterTriangleSource {
    let packed = le_u32(entry, 8);
    let geometry = le_u32(entry, 12);
    ClusterTriangleSource {
        triangle_count: packed & 0x1ff,
        vertex_count: (packed >> 9) & 0x1ff,
        index_type: (packed >> 24) & 0xf,
        geometry_flags: geometry >> 29,
        index_stride: u64::from(le_u16(entry, 16)),
        vertex_stride: u64::from(le_u16(entry, 18)),
        index_buffer: le_u64(entry, 24),
        vertex_buffer: le_u64(entry, 32),
    }
}

fn cluster_geometry_flags(flags: u32) -> u32 {
    let mut result = 0;
    if flags & 4 != 0 {
        result |= 1;
    }
    if flags & 2 != 0 {
        result |= 2;
    }
    result
}

fn cluster_index_buffer(
    capture: &Capture,
    key: StructureKey,
    address: u64,
    index_type: u32,
    stride: u64,
) -> Result<Option<IndexBuffer>, Error> {
    if index_type == 0 {
        return Ok(None);
    }
    let format = match index_type {
        1 => IndexFormat::U8,
        2 => IndexFormat::U16,
        4 => IndexFormat::U32,
        other => {
            return Err(acceleration_error(
                AccelerationError::UnsupportedIndexFormat { format: other },
            ));
        }
    };
    if address == 0 {
        return Err(acceleration_error(AccelerationError::MissingIndexBuffer {
            id: key.id,
            offset: key.offset,
            geometry: 0,
        }));
    }
    let slice = slice_at_address(capture, address).ok_or(acceleration_error(
        AccelerationError::UnresolvedPointer { address },
    ))?;
    Ok(Some(IndexBuffer {
        slice,
        format,
        stride,
    }))
}

fn cluster_vertex_buffer(
    capture: &Capture,
    address: u64,
    stride: u64,
    vertex_format: PixelFormat,
) -> Result<Option<BufferStride>, Error> {
    if address == 0 {
        return Ok(None);
    }
    let slice = slice_at_address(capture, address).ok_or(acceleration_error(
        AccelerationError::UnresolvedPointer { address },
    ))?;
    let stride = if stride == 0 {
        u64::from(vertex_format.block().bytes)
    } else {
        stride
    };
    Ok(Some(BufferStride {
        buffer: slice.buffer,
        offset: slice.offset,
        stride,
    }))
}

fn cluster_geometry(
    triangle_count: u32,
    vertex_format: PixelFormat,
    vertices: Option<BufferStride>,
    index: Option<IndexBuffer>,
    flags: u32,
    unsupported: &'static str,
) -> GeometryInput {
    match (vertices, index) {
        (Some(vertex), Some(index)) => GeometryInput::Triangles(TriangleGeometryInput {
            flags,
            vertices: vec![vertex],
            vertex_format,
            index: Some(index),
            transform: None,
            transform_layout: TransformLayout::RowMajor,
            primitive_count: triangle_count,
            primitive_offset: 0,
            first_vertex: 0,
            transform_offset: 0,
            indirect: false,
        }),
        _ => GeometryInput::Unsupported {
            kind: unsupported,
            primitive_count: u64::from(triangle_count),
        },
    }
}

fn cluster_triangle_format(build: &ClusterBuild) -> Option<PixelFormat> {
    match &build.input {
        ClusterInput::TriangleCluster { vertex_format, .. } => {
            PixelFormat::from_vulkan_code(*vertex_format)
        }
        _ => None,
    }
}

#[derive(Clone)]
struct ClusterTemplateInfo {
    vertex_format: PixelFormat,
    triangle_count: u32,
    index: Option<IndexBuffer>,
}

fn cluster_move_kind(kind: u32) -> StructureKind {
    match kind {
        0 => StructureKind::ClusterBottomLevel,
        1 => StructureKind::Cluster,
        2 => StructureKind::ClusterTemplate,
        _ => StructureKind::Cluster,
    }
}

fn cluster_structures(
    capture: &Capture,
    contents: &FrameContents<'_>,
    event: u32,
    build: &ClusterBuild,
    templates: &BTreeMap<StructureKey, ClusterTemplateInfo>,
    latest: &BTreeMap<StructureKey, StructureInput>,
) -> Result<Vec<(StructureInput, Option<ClusterTemplateInfo>)>, Error> {
    if build.op_type == CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES
        || build.op_mode == CLUSTER_OP_MODE_COMPUTE_SIZES
    {
        return Ok(Vec::new());
    }
    let Some(entry_size) = ClusterBuild::entry_size(build.op_type) else {
        return Ok(Vec::new());
    };
    let count = cluster_build_count(contents, build)?;
    let mut out = Vec::new();
    for index in 0..count {
        let Some(key) = cluster_destination(capture, contents, build, index)? else {
            continue;
        };
        let entry = cluster_entry(contents, build, index, entry_size)?;
        let mut template = None;
        let structure = match build.op_type {
            CLUSTER_OP_MOVE_OBJECTS => {
                let address = le_u64(entry, 0);
                if address == 0 {
                    return Err(invalid_structure(
                        key,
                        "cluster move source address is zero",
                    ));
                }
                let source = structure_key_at_address(capture, address).ok_or({
                    acceleration_error(AccelerationError::UnresolvedPointer { address })
                })?;
                let kind = match &build.input {
                    ClusterInput::MoveObjects { kind, .. } => cluster_move_kind(*kind),
                    _ => StructureKind::Cluster,
                };
                let geometries = latest
                    .get(&source)
                    .map(|structure| structure.geometries.clone())
                    .unwrap_or_default();
                StructureInput {
                    event,
                    key,
                    kind,
                    flags: build.flags,
                    geometries,
                    instances: None,
                    source: Some(source),
                }
            }
            CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL => {
                let references = le_u32(entry, 0);
                let geometries = if references == 0 {
                    Vec::new()
                } else {
                    let address = le_u64(entry, 8);
                    if address == 0 || slice_at_address(capture, address).is_none() {
                        return Err(acceleration_error(AccelerationError::UnresolvedPointer {
                            address,
                        }));
                    }
                    vec![GeometryInput::Unsupported {
                        kind: "cluster-references",
                        primitive_count: u64::from(references),
                    }]
                };
                StructureInput {
                    event,
                    key,
                    kind: StructureKind::ClusterBottomLevel,
                    flags: build.flags,
                    geometries,
                    instances: None,
                    source: None,
                }
            }
            CLUSTER_OP_BUILD_TRIANGLE_CLUSTER | CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE => {
                let vertex_format = cluster_triangle_format(build).ok_or({
                    acceleration_error(AccelerationError::UnknownVertexFormat {
                        format: match &build.input {
                            ClusterInput::TriangleCluster { vertex_format, .. } => *vertex_format,
                            _ => 0,
                        },
                    })
                })?;
                let source = parse_cluster_triangle(entry);
                let index = cluster_index_buffer(
                    capture,
                    key,
                    source.index_buffer,
                    source.index_type,
                    source.index_stride,
                )?;
                let vertices = cluster_vertex_buffer(
                    capture,
                    source.vertex_buffer,
                    source.vertex_stride,
                    vertex_format,
                )?;
                let template_build = build.op_type == CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE;
                let _ = source.vertex_count;
                if template_build {
                    template = Some(ClusterTemplateInfo {
                        vertex_format,
                        triangle_count: source.triangle_count,
                        index,
                    });
                }
                let geometry = cluster_geometry(
                    source.triangle_count,
                    vertex_format,
                    vertices,
                    index,
                    cluster_geometry_flags(source.geometry_flags),
                    if template_build {
                        "cluster-template"
                    } else {
                        "cluster-triangles"
                    },
                );
                StructureInput {
                    event,
                    key,
                    kind: if template_build {
                        StructureKind::ClusterTemplate
                    } else {
                        StructureKind::Cluster
                    },
                    flags: build.flags,
                    geometries: vec![geometry],
                    instances: None,
                    source: None,
                }
            }
            CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER => {
                let template_address = le_u64(entry, 8);
                let vertex_address = le_u64(entry, 16);
                let vertex_stride = le_u64(entry, 24);
                let template_key = structure_key_at_address(capture, template_address);
                let info = template_key.and_then(|key| templates.get(&key));
                let geometry = match info {
                    Some(info) => {
                        let vertices = cluster_vertex_buffer(
                            capture,
                            vertex_address,
                            vertex_stride,
                            info.vertex_format,
                        )?;
                        cluster_geometry(
                            info.triangle_count,
                            info.vertex_format,
                            vertices,
                            info.index,
                            0,
                            "cluster-instantiation",
                        )
                    }
                    None => GeometryInput::Unsupported {
                        kind: "cluster-instantiation",
                        primitive_count: 0,
                    },
                };
                StructureInput {
                    event,
                    key,
                    kind: StructureKind::Cluster,
                    flags: build.flags,
                    geometries: vec![geometry],
                    instances: None,
                    source: template_key,
                }
            }
            _ => continue,
        };
        out.push((structure, template));
    }
    Ok(out)
}

fn partition_structure_input(
    capture: &Capture,
    contents: &FrameContents<'_>,
    event: u32,
    build: &PartitionedBuild,
) -> Result<StructureInput, Error> {
    let key = StructureKey {
        id: build.destination.buffer,
        offset: build.destination.offset,
    };
    if build.src_infos_count.buffer.is_none() {
        return Err(invalid_structure(
            key,
            "partitioned acceleration structure srcInfosCount has no buffer",
        ));
    }
    let command_count = contents.u32(build.src_infos_count.buffer, build.src_infos_count.offset)?;
    let mut writes: BTreeMap<u32, ExplicitInstance> = BTreeMap::new();
    let mut partitions: BTreeMap<u32, u32> = BTreeMap::new();
    let mut translations: BTreeMap<u32, [f32; 3]> = BTreeMap::new();
    if command_count > 0 {
        if build.src_infos.buffer.is_none() {
            return Err(invalid_structure(
                key,
                "partitioned acceleration structure srcInfos has no buffer",
            ));
        }
        let size = u64::from(command_count)
            .checked_mul(24)
            .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?;
        let commands = contents.region(build.src_infos.buffer, build.src_infos.offset, size)?;
        for command_index in 0..command_count as usize {
            let base = command_index * 24;
            let op_type = le_u32(commands, base);
            let arg_count = le_u32(commands, base + 4);
            let address = le_u64(commands, base + 8);
            let stride_raw = le_u64(commands, base + 16);
            let struct_size = match op_type {
                0 => 104u64,
                1 | 2 => 16,
                other => {
                    return Err(invalid_structure(
                        key,
                        format!(
                            "partitioned acceleration structure operation type {other} is not modeled"
                        ),
                    ));
                }
            };
            if arg_count == 0 || address == 0 {
                continue;
            }
            let slice = slice_at_address(capture, address)
                .ok_or({ acceleration_error(AccelerationError::UnresolvedPointer { address }) })?;
            let stride = if stride_raw == 0 {
                struct_size
            } else {
                stride_raw
            };
            if stride < struct_size && arg_count > 1 {
                return Err(invalid_structure(
                    key,
                    format!(
                        "partitioned acceleration structure argument stride {stride} is smaller than its {struct_size}-byte entry"
                    ),
                ));
            }
            let size = stride
                .checked_mul(u64::from(arg_count - 1))
                .and_then(|value| value.checked_add(struct_size))
                .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?;
            let args = contents.region(slice.buffer, slice.offset, size)?;
            let stride = usize::try_from(stride)
                .map_err(|_| acceleration_error(AccelerationError::OffsetOverflow))?;
            let struct_size = usize::try_from(struct_size)
                .map_err(|_| acceleration_error(AccelerationError::OffsetOverflow))?;
            for arg_index in 0..arg_count as usize {
                let start = arg_index
                    .checked_mul(stride)
                    .ok_or(acceleration_error(AccelerationError::OffsetOverflow))?;
                let entry = args.get(start..start + struct_size).ok_or({
                    invalid_structure(key, "partitioned acceleration structure argument truncated")
                })?;
                match op_type {
                    0 => {
                        let mut transform = [[0f32; 4]; 3];
                        for (row, values) in transform.iter_mut().enumerate() {
                            for (column, value) in values.iter_mut().enumerate() {
                                *value = le_f32(entry, (row * 4 + column) * 4);
                            }
                        }
                        let instance_index = le_u32(entry, 88);
                        partitions.insert(instance_index, le_u32(entry, 92));
                        writes.insert(
                            instance_index,
                            ExplicitInstance {
                                transform,
                                custom_index: le_u32(entry, 72) & 0x00ff_ffff,
                                mask: le_u32(entry, 76) & 0xff,
                                sbt_offset: le_u32(entry, 80) & 0x00ff_ffff,
                                flags: le_u32(entry, 84),
                                reference: le_u64(entry, 96),
                            },
                        );
                    }
                    1 => {
                        let instance_index = le_u32(entry, 0);
                        if let Some(instance) = writes.get_mut(&instance_index) {
                            instance.sbt_offset = le_u32(entry, 4) & 0x00ff_ffff;
                            instance.reference = le_u64(entry, 8);
                        }
                    }
                    2 => {
                        translations.insert(
                            le_u32(entry, 0),
                            [le_f32(entry, 4), le_f32(entry, 8), le_f32(entry, 12)],
                        );
                    }
                    _ => unreachable!("operation type checked above"),
                }
            }
        }
    }
    if build.enable_partition_translation {
        for (instance_index, instance) in writes.iter_mut() {
            if let Some(partition) = partitions.get(instance_index)
                && let Some(translation) = translations.get(partition)
            {
                instance.transform[0][3] += translation[0];
                instance.transform[1][3] += translation[1];
                instance.transform[2][3] += translation[2];
            }
        }
    }
    let entries: Vec<ExplicitInstance> = writes
        .into_values()
        .filter(|instance| instance.reference != 0)
        .collect();
    let instance_count = u32::try_from(entries.len())
        .map_err(|_| acceleration_error(AccelerationError::OffsetOverflow))?;
    Ok(StructureInput {
        event,
        key,
        kind: StructureKind::TopLevel,
        flags: build.flags,
        geometries: Vec::new(),
        instances: Some(InstancesInput {
            data: BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
            count: instance_count,
            primitive_offset: 0,
            layout: InstanceLayout::Explicit(entries),
            motion: None,
            indirect: false,
        }),
        source: build.source.map(|slice| StructureKey {
            id: slice.buffer,
            offset: slice.offset,
        }),
    })
}

fn scene_input(capture: &Capture, frame: &Frame) -> Result<Input, Error> {
    let mut input = Input {
        frame: frame.frame,
        ..Input::default()
    };
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::Buffer(buffer) => {
                if let Some(&base) = capture.buffer_addresses.get(&entry.id)
                    && buffer.size > 0
                {
                    input.address_space.push(AddressRange {
                        base,
                        size: buffer.size,
                        resource: entry.id,
                    });
                }
            }
            Object::AccelerationStructure(structure) => {
                let reference = structure
                    .nv
                    .as_ref()
                    .map_or(structure.device_address, |nv| nv.handle);
                if reference != 0 {
                    input.references.insert(
                        reference,
                        StructureKey {
                            id: entry.id,
                            offset: 0,
                        },
                    );
                }
            }
            _ => {}
        }
    }
    let builds = event_builds(capture, frame)?;
    let micromaps = event_micromaps(capture, frame)?;
    let clusters = event_clusters(capture, frame)?;
    let partitions = event_partitions(capture, frame)?;
    let contents = FrameContents {
        capture,
        frame: frame.frame,
    };
    let mut latest: BTreeMap<StructureKey, StructureInput> = BTreeMap::new();
    let mut templates: BTreeMap<StructureKey, ClusterTemplateInfo> = BTreeMap::new();
    let mut structures: BTreeMap<StructureKey, Vec<StructureInput>> = BTreeMap::new();
    for event in &frame.events {
        let Some(command) = event.command else {
            continue;
        };
        if let Some(batch) = builds.get(&command) {
            for build in batch {
                let structure = structure_input(capture, event.id.raw(), build)?;
                latest.insert(structure.key, structure.clone());
                structures.entry(structure.key).or_default().push(structure);
            }
        }
        if let Some(batch) = micromaps.get(&command) {
            for build in batch {
                let structure = micromap_structure_input(event.id.raw(), build);
                latest.insert(structure.key, structure.clone());
                structures.entry(structure.key).or_default().push(structure);
            }
        }
        if let Some(batch) = clusters.get(&command) {
            for build in batch {
                for (structure, template) in cluster_structures(
                    capture,
                    &contents,
                    event.id.raw(),
                    build,
                    &templates,
                    &latest,
                )? {
                    if let Some(template) = template {
                        templates.insert(structure.key, template);
                    }
                    latest.insert(structure.key, structure.clone());
                    structures.entry(structure.key).or_default().push(structure);
                }
            }
        }
        if let Some(batch) = partitions.get(&command) {
            for build in batch {
                let structure =
                    partition_structure_input(capture, &contents, event.id.raw(), build)?;
                latest.insert(structure.key, structure.clone());
                structures.entry(structure.key).or_default().push(structure);
            }
        }
    }
    input.structures = structures.into_values().flatten().collect();
    Ok(input)
}

pub fn scene(capture: &Capture, frame: &Frame) -> Result<Scene, Error> {
    let input = scene_input(capture, frame)?;
    let contents = FrameContents {
        capture,
        frame: frame.frame,
    };
    Ok(input.decode(&contents)?)
}

pub fn acceleration_text(
    capture: &mut Capture,
    path: &Path,
    frame: &Frame,
    event: Option<u32>,
    id: Option<u32>,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    capture.attach_content(path, |candidate, _, _| candidate == frame.frame)?;
    let scene = scene(capture, frame)?;
    crate::adapter::acceleration::finish(&scene, Selection { event, id }, out, force)
}

pub fn acceleration_json(
    capture: &mut Capture,
    path: &Path,
    frame: &Frame,
    event: Option<u32>,
    id: Option<u32>,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    capture.attach_content(path, |candidate, _, _| candidate == frame.frame)?;
    let scene = scene(capture, frame)?;
    crate::adapter::acceleration::finish_json(&scene, Selection { event, id }, out, force)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::GraphicsApi;
    use lampas_frame::{Capture as FrameCapture, Frame, FrameOp};
    use lampas_model::vulkan::{
        self as mv, AccelerationStructure, Buffer, BufferSlice as VulkanSlice, BuildGeometry,
        BuildRange, BuildRanges, Completeness, Content, ContentSnapshot, MemoryBinding, Object,
        Recording, Submission, SubmissionKind,
    };

    fn buffer(size: u64) -> Object {
        Object::Buffer(Buffer {
            size,
            usage: 0,
            usage_flags2: false,
            flags: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            device_address_alignment: None,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        })
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn instance(reference: u64) -> Vec<u8> {
        let mut bytes = floats(&[
            1.0, 0.0, 0.0, 10.0, 0.0, 1.0, 0.0, 20.0, 0.0, 0.0, 1.0, 30.0,
        ]);
        bytes.extend_from_slice(&(5u32 | (0x7fu32 << 24)).to_le_bytes());
        bytes.extend_from_slice(&(7u32 | (4u32 << 24)).to_le_bytes());
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes
    }

    #[test]
    fn classifies_captured_acceleration_structure_kinds() {
        let mut capture = FrameCapture::blank(GraphicsApi::Vulkan);
        for (raw, kind) in [
            (1u32, 0u32),
            (2, 1),
            (3, 1_000_648_000),
            (4, 2),
            (5, 1_000_623_000),
        ] {
            capture.objects.insert(
                ObjectId::from_raw(raw),
                None,
                String::new(),
                Object::AccelerationStructure(AccelerationStructure {
                    kind,
                    flags: 0,
                    size: 0,
                    device_address: 0,
                    backing: None,
                    backing_offset: 0,
                    nv: None,
                }),
            );
        }
        let build = |destination: u32| mv::AccelerationStructureBuild {
            destination: ObjectId::from_raw(destination),
            source: None,
            ty: match destination {
                1 => 0,
                3 => 1_000_648_000,
                4 => 2,
                5 => 1_000_623_000,
                _ => 1,
            },
            flags: 0,
            mode: 0,
            geometries: Vec::new(),
            ranges: BuildRanges::Direct(Vec::new()),
            scratch: VulkanSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
        };
        assert_eq!(structure_kind(&capture, &build(1)), StructureKind::TopLevel);
        assert_eq!(
            structure_kind(&capture, &build(2)),
            StructureKind::BottomLevel
        );
        assert_eq!(structure_kind(&capture, &build(3)), StructureKind::MidLevel);
        assert_eq!(
            structure_kind(&capture, &build(4)),
            StructureKind::BottomLevel
        );
        assert_eq!(
            structure_kind(&capture, &build(5)),
            StructureKind::OpacityMicromap
        );
        let generic_mid = mv::AccelerationStructureBuild {
            destination: ObjectId::from_raw(4),
            source: None,
            ty: 1_000_648_000,
            flags: 0,
            mode: 0,
            geometries: Vec::new(),
            ranges: BuildRanges::Direct(Vec::new()),
            scratch: VulkanSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
        };
        assert_eq!(
            structure_kind(&capture, &generic_mid),
            StructureKind::MidLevel
        );
    }

    #[test]
    fn vulkan_scene_reports_opacity_micromap_builds_and_omm_triangles() {
        let mut capture = FrameCapture::blank(GraphicsApi::Vulkan);
        for (raw, size) in [(1u32, 36u64), (2, 4)] {
            capture
                .objects
                .insert(ObjectId::from_raw(raw), None, String::new(), buffer(size));
        }
        capture.objects.insert(
            ObjectId::from_raw(3),
            None,
            String::new(),
            Object::Micromap(mv::Micromap {
                kind: 0,
                flags: 0,
                size: 1024,
                device_address: 0x8000,
                backing: None,
                backing_offset: 0,
            }),
        );
        capture.objects.insert(
            ObjectId::from_raw(4),
            None,
            String::new(),
            Object::AccelerationStructure(AccelerationStructure {
                kind: 1,
                flags: 0,
                size: 1024,
                device_address: 0x9000,
                backing: None,
                backing_offset: 0,
                nv: None,
            }),
        );
        let resource = ObjectId::from_raw(1);
        let mut entry = lampas_frame::capture::ResourceContent::default();
        entry.insert(ContentSnapshot {
            stage: lampas_model::ContentStage::End,
            layouts: Vec::new(),
            content: Content::Buffer {
                buffer: resource,
                data: floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
            },
            completeness: Completeness::complete(),
        });
        capture.contents.insert((0, resource), entry);
        let recording = 2u32;
        capture.seed_commands(
            recording,
            ObjectId::from_raw(100),
            vec![
                Command::BuildMicromaps {
                    builds: vec![MicromapBuild {
                        destination: ObjectId::from_raw(3),
                        kind: 0,
                        flags: 1,
                        mode: 0,
                        usage_counts: vec![mv::MicromapUsageCount {
                            format: 1,
                            count: 1,
                            subdivision_level: 0,
                        }],
                        data: VulkanSlice {
                            buffer: ObjectId::NONE,
                            offset: 0,
                        },
                        scratch: VulkanSlice {
                            buffer: ObjectId::NONE,
                            offset: 0,
                        },
                        triangle_array: VulkanSlice {
                            buffer: ObjectId::NONE,
                            offset: 0,
                        },
                        triangle_stride: 8,
                    }],
                },
                Command::BuildAccelerationStructures {
                    builds: vec![mv::AccelerationStructureBuild {
                        destination: ObjectId::from_raw(4),
                        source: None,
                        ty: 1,
                        flags: 0,
                        mode: 0,
                        geometries: vec![BuildGeometry::Triangles {
                            flags: 1,
                            vertex: VulkanSlice {
                                buffer: ObjectId::from_raw(1),
                                offset: 0,
                            },
                            vertex_format: 106,
                            vertex_stride: 12,
                            max_vertex: 2,
                            index: None,
                            index_type: INDEX_TYPE_NONE,
                            transform: None,
                            micromap: Some(MicromapGeometry {
                                micromap: ObjectId::from_raw(3),
                                index_type: INDEX_TYPE_UINT32,
                                index_buffer: Some(VulkanSlice {
                                    buffer: ObjectId::from_raw(2),
                                    offset: 0,
                                }),
                                index_stride: 4,
                                base_triangle: 2,
                                usage_counts: Vec::new(),
                                khr: false,
                            }),
                        }],
                        ranges: BuildRanges::Direct(vec![BuildRange {
                            primitive_count: 1,
                            primitive_offset: 0,
                            first_vertex: 0,
                            transform_offset: 0,
                        }]),
                        scratch: VulkanSlice {
                            buffer: ObjectId::NONE,
                            offset: 0,
                        },
                    }],
                },
            ],
        );
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: ObjectId::from_raw(100),
                recording,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
        let frame = Frame::build(&capture, 0).unwrap();
        let scene = scene(&capture, &frame).unwrap();
        assert_eq!(scene.structures.len(), 2);
        let micromap = &scene.structures[0];
        assert_eq!(micromap.kind, StructureKind::OpacityMicromap);
        assert_eq!(micromap.event, 1);
        assert_eq!(micromap.flags, 1);
        let bottom = &scene.structures[1];
        assert_eq!(bottom.kind, StructureKind::BottomLevel);
        assert_eq!(bottom.event, 2);
        let crate::acceleration::Geometry::Triangles(triangles) = &bottom.geometries[0] else {
            panic!("expected triangles");
        };
        assert_eq!(
            triangles.omm,
            Some(OmmLinkage {
                index: Some(IndexBuffer {
                    slice: BufferSlice {
                        buffer: ObjectId::from_raw(2),
                        offset: 0,
                    },
                    format: IndexFormat::U32,
                    stride: 0,
                }),
                index_format: INDEX_TYPE_UINT32,
                base_location: 2,
                array: Some(BufferSlice {
                    buffer: ObjectId::from_raw(3),
                    offset: 0,
                }),
            })
        );
        assert_eq!(triangles.triangles().len(), 1);
        let report = crate::adapter::acceleration::report(&scene, Selection::default());
        assert!(
            report.contains("structure 3 offset 0 kind opacity-micromap flags 1 event 1"),
            "{report}"
        );
        assert!(
            report.contains("geometry 0 omm-triangles flags 1"),
            "{report}"
        );
        assert!(
            report.contains("geometry 0 omm indices 2@0 index-format U32_UINT base 2 array 3@0"),
            "{report}"
        );
    }

    #[test]
    fn vulkan_scene_reports_khr_opacity_micromap_acceleration_structures() {
        let mut capture = FrameCapture::blank(GraphicsApi::Vulkan);
        for (raw, size) in [(1u32, 36u64), (2, 4)] {
            capture
                .objects
                .insert(ObjectId::from_raw(raw), None, String::new(), buffer(size));
        }
        for (raw, kind, address) in [(3u32, 1_000_623_000u32, 0x8000u64), (4, 1, 0x9000)] {
            capture.objects.insert(
                ObjectId::from_raw(raw),
                None,
                String::new(),
                Object::AccelerationStructure(AccelerationStructure {
                    kind,
                    flags: 0,
                    size: 1024,
                    device_address: address,
                    backing: None,
                    backing_offset: 0,
                    nv: None,
                }),
            );
        }
        let resource = ObjectId::from_raw(1);
        let mut entry = lampas_frame::capture::ResourceContent::default();
        entry.insert(ContentSnapshot {
            stage: lampas_model::ContentStage::End,
            layouts: Vec::new(),
            content: Content::Buffer {
                buffer: resource,
                data: floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
            },
            completeness: Completeness::complete(),
        });
        capture.contents.insert((0, resource), entry);
        let recording = 2u32;
        capture.seed_commands(
            recording,
            ObjectId::from_raw(100),
            vec![
                Command::BuildAccelerationStructures {
                    builds: vec![mv::AccelerationStructureBuild {
                        destination: ObjectId::from_raw(3),
                        source: None,
                        ty: 1_000_623_000,
                        flags: 1,
                        mode: 0,
                        geometries: vec![BuildGeometry::Micromap {
                            flags: 0,
                            usage_counts: vec![mv::MicromapUsageCount {
                                format: 1,
                                count: 1,
                                subdivision_level: 0,
                            }],
                            data: VulkanSlice {
                                buffer: ObjectId::from_raw(1),
                                offset: 0,
                            },
                            triangle_array: VulkanSlice {
                                buffer: ObjectId::from_raw(2),
                                offset: 0,
                            },
                            triangle_stride: 8,
                        }],
                        ranges: BuildRanges::Direct(vec![BuildRange::default()]),
                        scratch: VulkanSlice {
                            buffer: ObjectId::NONE,
                            offset: 0,
                        },
                    }],
                },
                Command::BuildAccelerationStructures {
                    builds: vec![mv::AccelerationStructureBuild {
                        destination: ObjectId::from_raw(4),
                        source: None,
                        ty: 1,
                        flags: 1,
                        mode: 0,
                        geometries: vec![BuildGeometry::Triangles {
                            flags: 0,
                            vertex: VulkanSlice {
                                buffer: ObjectId::from_raw(1),
                                offset: 0,
                            },
                            vertex_format: 106,
                            vertex_stride: 12,
                            max_vertex: 2,
                            index: None,
                            index_type: INDEX_TYPE_NONE,
                            transform: None,
                            micromap: Some(MicromapGeometry {
                                micromap: ObjectId::from_raw(3),
                                index_type: INDEX_TYPE_UINT32,
                                index_buffer: Some(VulkanSlice {
                                    buffer: ObjectId::from_raw(2),
                                    offset: 0,
                                }),
                                index_stride: 4,
                                base_triangle: 2,
                                usage_counts: Vec::new(),
                                khr: true,
                            }),
                        }],
                        ranges: BuildRanges::Direct(vec![BuildRange {
                            primitive_count: 1,
                            primitive_offset: 0,
                            first_vertex: 0,
                            transform_offset: 0,
                        }]),
                        scratch: VulkanSlice {
                            buffer: ObjectId::NONE,
                            offset: 0,
                        },
                    }],
                },
            ],
        );
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: ObjectId::from_raw(100),
                recording,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
        let frame = Frame::build(&capture, 0).unwrap();
        let scene = scene(&capture, &frame).unwrap();
        assert_eq!(scene.structures.len(), 2);
        let micromap = &scene.structures[0];
        assert_eq!(micromap.kind, StructureKind::OpacityMicromap);
        assert_eq!(micromap.event, 1);
        assert!(micromap.geometries.is_empty());
        assert_eq!(micromap.flags, 1);
        let bottom = &scene.structures[1];
        assert_eq!(bottom.kind, StructureKind::BottomLevel);
        assert_eq!(bottom.event, 2);
        let crate::acceleration::Geometry::Triangles(triangles) = &bottom.geometries[0] else {
            panic!("expected triangles");
        };
        assert_eq!(
            triangles.omm,
            Some(OmmLinkage {
                index: Some(IndexBuffer {
                    slice: BufferSlice {
                        buffer: ObjectId::from_raw(2),
                        offset: 0,
                    },
                    format: IndexFormat::U32,
                    stride: 0,
                }),
                index_format: INDEX_TYPE_UINT32,
                base_location: 2,
                array: Some(BufferSlice {
                    buffer: ObjectId::from_raw(3),
                    offset: 0,
                }),
            })
        );
        let report = crate::adapter::acceleration::report(&scene, Selection::default());
        assert!(
            report.contains(
                "structure 3 offset 0 kind opacity-micromap flags 1 event 1 geometries 0 instances 0 primitives 0"
            ),
            "{report}"
        );
        assert!(
            report.contains("geometry 0 omm indices 2@0 index-format U32_UINT base 2 array 3@0"),
            "{report}"
        );
    }

    #[test]
    fn vulkan_scene_decodes_builds_and_instances() {
        let mut capture = FrameCapture::blank(GraphicsApi::Vulkan);
        for (raw, size) in [(1u32, 36u64), (2, 6), (3, 64)] {
            capture
                .objects
                .insert(ObjectId::from_raw(raw), None, String::new(), buffer(size));
        }
        capture.objects.insert(
            ObjectId::from_raw(4),
            None,
            String::new(),
            Object::AccelerationStructure(AccelerationStructure {
                kind: 1,
                flags: 0,
                size: 1024,
                device_address: 0x5000,
                backing: None,
                backing_offset: 0,
                nv: None,
            }),
        );
        capture.objects.insert(
            ObjectId::from_raw(5),
            None,
            String::new(),
            Object::AccelerationStructure(AccelerationStructure {
                kind: 0,
                flags: 0,
                size: 1024,
                device_address: 0x6000,
                backing: None,
                backing_offset: 0,
                nv: None,
            }),
        );
        for (raw, content) in [
            (1u32, floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0])),
            (
                2,
                0u16.to_le_bytes()
                    .into_iter()
                    .chain(1u16.to_le_bytes())
                    .chain(2u16.to_le_bytes())
                    .collect(),
            ),
            (3, instance(0x5000)),
        ] {
            let resource = ObjectId::from_raw(raw);
            let mut entry = lampas_frame::capture::ResourceContent::default();
            entry.insert(ContentSnapshot {
                stage: lampas_model::ContentStage::End,
                layouts: Vec::new(),
                content: Content::Buffer {
                    buffer: resource,
                    data: content,
                },
                completeness: Completeness::complete(),
            });
            capture.contents.insert((0, resource), entry);
        }
        let build = |destination: u32| mv::AccelerationStructureBuild {
            destination: ObjectId::from_raw(destination),
            source: None,
            ty: if destination == 4 { 1 } else { 0 },
            flags: 0,
            mode: 0,
            geometries: Vec::new(),
            ranges: BuildRanges::Direct(vec![]),
            scratch: VulkanSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
        };
        let mut blas = build(4);
        blas.geometries = vec![BuildGeometry::Triangles {
            flags: 1,
            vertex: VulkanSlice {
                buffer: ObjectId::from_raw(1),
                offset: 0,
            },
            vertex_format: 106,
            vertex_stride: 12,
            max_vertex: 2,
            index: Some(VulkanSlice {
                buffer: ObjectId::from_raw(2),
                offset: 0,
            }),
            index_type: 0,
            transform: None,
            micromap: None,
        }];
        blas.ranges = BuildRanges::Direct(vec![BuildRange {
            primitive_count: 1,
            primitive_offset: 0,
            first_vertex: 0,
            transform_offset: 0,
        }]);
        let mut tlas = build(5);
        tlas.geometries = vec![BuildGeometry::Instances {
            flags: 0,
            instances: VulkanSlice {
                buffer: ObjectId::from_raw(3),
                offset: 0,
            },
            array_of_pointers: false,
        }];
        tlas.ranges = BuildRanges::Direct(vec![BuildRange {
            primitive_count: 1,
            primitive_offset: 0,
            first_vertex: 0,
            transform_offset: 0,
        }]);
        let recording = 2u32;
        capture.seed_commands(
            recording,
            ObjectId::from_raw(100),
            vec![Command::BuildAccelerationStructures {
                builds: vec![blas, tlas],
            }],
        );
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: ObjectId::from_raw(100),
                recording,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
        let frame = Frame::build(&capture, 0).unwrap();
        let scene = scene(&capture, &frame).unwrap();
        assert_eq!(scene.frame, 0);
        assert_eq!(scene.structures.len(), 2);
        let bottom = &scene.structures[0];
        assert_eq!(
            bottom.key,
            StructureKey {
                id: ObjectId::from_raw(4),
                offset: 0
            }
        );
        assert_eq!(bottom.event, 1);
        assert_eq!(bottom.geometries[0].triangles().len(), 1);
        assert_eq!(
            bottom.geometries[0].triangles()[0].vertices,
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        let top = &scene.structures[1];
        assert_eq!(
            top.key,
            StructureKey {
                id: ObjectId::from_raw(5),
                offset: 0
            }
        );
        assert_eq!(top.instances.len(), 1);
        assert_eq!(
            top.instances[0].structure,
            Some(StructureKey {
                id: ObjectId::from_raw(4),
                offset: 0
            })
        );
        assert_eq!(top.instances[0].custom_index, 5);
        assert_eq!(top.instances[0].mask, 0x7f);
        assert_eq!(top.instances[0].sbt_offset, 7);
        assert_eq!(top.instances[0].flags, 4);
        let report = crate::adapter::acceleration::report(&scene, Selection::default());
        assert!(
            report.contains("structure 4 offset 0 kind bottom"),
            "{report}"
        );
        assert!(report.contains("structure 5 offset 0 kind top"), "{report}");
        assert!(report.contains("instance 0 blas 4@0"), "{report}");
    }

    #[test]
    fn vulkan_scene_decodes_dense_geometry_format_triangles() {
        let mut capture = FrameCapture::blank(GraphicsApi::Vulkan);
        capture
            .objects
            .insert(ObjectId::from_raw(1), None, String::new(), buffer(256));
        capture.objects.insert(
            ObjectId::from_raw(4),
            None,
            String::new(),
            Object::AccelerationStructure(AccelerationStructure {
                kind: 1,
                flags: 0,
                size: 1024,
                device_address: 0x9000,
                backing: None,
                backing_offset: 0,
                nv: None,
            }),
        );
        let resource = ObjectId::from_raw(1);
        let hex = concat!(
            "0610c20e7ffeffff33ffffff030000006400000000a000a05005820100000000",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "000000000000000000000000000000000000000000000000000000000000007c",
            "060840068000000073000000a30000000a00002044332211810c10f000100000",
            "000000000000000000000000000001d007000000000000000000000000000000",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "0000000000000000000000000000000000000000000000000000000000000000"
        );
        let data = hex
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        let mut entry = lampas_frame::capture::ResourceContent::default();
        entry.insert(ContentSnapshot {
            stage: lampas_model::ContentStage::End,
            layouts: Vec::new(),
            content: Content::Buffer {
                buffer: resource,
                data,
            },
            completeness: Completeness::complete(),
        });
        capture.contents.insert((0, resource), entry);
        let recording = 2u32;
        capture.seed_commands(
            recording,
            ObjectId::from_raw(100),
            vec![Command::BuildAccelerationStructures {
                builds: vec![mv::AccelerationStructureBuild {
                    destination: ObjectId::from_raw(4),
                    source: None,
                    ty: 1,
                    flags: 0,
                    mode: 0,
                    geometries: vec![BuildGeometry::DenseGeometryFormatTriangles {
                        flags: 1,
                        compressed_data: VulkanSlice {
                            buffer: resource,
                            offset: 0,
                        },
                        data_size: 256,
                        num_triangles: 4,
                        num_vertices: 8,
                        max_primitive_index: 102,
                        max_geometry_index: 1000,
                        format: 0,
                    }],
                    ranges: BuildRanges::Direct(vec![BuildRange::default()]),
                    scratch: VulkanSlice {
                        buffer: ObjectId::NONE,
                        offset: 0,
                    },
                }],
            }],
        );
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: ObjectId::from_raw(100),
                recording,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
        let frame = Frame::build(&capture, 0).unwrap();
        let scene = scene(&capture, &frame).unwrap();
        assert_eq!(scene.structures.len(), 1);
        let structure = &scene.structures[0];
        assert_eq!(structure.geometries[0].primitive_count(), 4);
        assert_eq!(structure.geometries[0].triangles().len(), 4);
        assert_eq!(
            structure.geometries[0].triangles()[2].vertices[2],
            [0.0, 7.0, 1.0]
        );
        let report = crate::adapter::acceleration::report(&scene, Selection::default());
        assert!(
            report.contains(
                "geometry 0 dense-geometry-format-triangles flags 1 primitives 4 data 1@0 data-size 256 vertices 8 max-primitive-index 102 max-geometry-index 1000 format DGF1 decoded 4"
            ),
            "{report}"
        );
        let view = crate::view::AccelerationView::new(&scene, Selection::default());
        let json = serde_json::to_value(&view).unwrap();
        let geometry = &json["structures"][0]["geometry"][0];
        assert_eq!(geometry["kind"], "dense-geometry-format-triangles");
        assert_eq!(geometry["primitives"], 4);
        assert_eq!(geometry["data_size"], 256);
        assert_eq!(geometry["format"], "DGF1");
        assert_eq!(geometry["decoded"], 4);
    }

    fn put_content(capture: &mut FrameCapture, resource: ObjectId, data: Vec<u8>) {
        let mut entry = lampas_frame::capture::ResourceContent::default();
        entry.insert(ContentSnapshot {
            stage: lampas_model::ContentStage::End,
            layouts: Vec::new(),
            content: Content::Buffer {
                buffer: resource,
                data,
            },
            completeness: Completeness::complete(),
        });
        capture.contents.insert((0, resource), entry);
    }

    fn add_buffer(
        capture: &mut FrameCapture,
        raw: u32,
        size: u64,
        base: u64,
        data: Option<Vec<u8>>,
    ) -> ObjectId {
        let id = ObjectId::from_raw(raw);
        capture
            .objects
            .insert(id, None, String::new(), buffer(size));
        capture.buffer_addresses.insert(id, base);
        if let Some(data) = data {
            put_content(capture, id, data);
        }
        id
    }

    fn submit_commands(capture: &mut FrameCapture, commands: Vec<Command>) {
        let recording = 2u32;
        capture.seed_commands(recording, ObjectId::from_raw(100), commands);
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: ObjectId::from_raw(100),
                recording,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
    }

    fn cluster_triangle_entry(
        triangle_count: u32,
        vertex_count: u32,
        index_type: u32,
        index_address: u64,
        vertex_address: u64,
    ) -> Vec<u8> {
        let mut entry = vec![0u8; 64];
        entry[0..4].copy_from_slice(&7u32.to_le_bytes());
        let packed = triangle_count | (vertex_count << 9) | (index_type << 24);
        entry[8..12].copy_from_slice(&packed.to_le_bytes());
        entry[24..32].copy_from_slice(&index_address.to_le_bytes());
        entry[32..40].copy_from_slice(&vertex_address.to_le_bytes());
        entry
    }

    fn cluster_input(vertex_format: u32) -> ClusterInput {
        ClusterInput::TriangleCluster {
            vertex_format,
            max_geometry_index_value: 1,
            max_cluster_unique_geometry_count: 1,
            max_cluster_triangle_count: 64,
            max_cluster_vertex_count: 64,
            max_total_triangle_count: 64,
            max_total_vertex_count: 64,
            min_position_truncate_bit_count: 0,
        }
    }

    #[test]
    fn vulkan_scene_decodes_cluster_builds_moves_and_exports_obj() {
        let mut capture = FrameCapture::blank(GraphicsApi::Vulkan);
        let vertices = floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let indices: Vec<u8> = [0u16, 1, 2]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let _vertices = add_buffer(&mut capture, 1, 36, 0x1000, Some(vertices));
        let _indices = add_buffer(&mut capture, 2, 6, 0x2000, Some(indices));
        let src_info = cluster_triangle_entry(1, 3, 2, 0x2000, 0x1000);
        let src_infos = add_buffer(&mut capture, 3, 64, 0x3000, Some(src_info));
        let destinations = add_buffer(&mut capture, 4, 512, 0x4000, None);
        let mut dst_array = Vec::new();
        dst_array.extend_from_slice(&0x4000u64.to_le_bytes());
        let dst_addresses = add_buffer(&mut capture, 5, 8, 0x5000, Some(dst_array));
        let mut count_one = Vec::new();
        count_one.extend_from_slice(&1u32.to_le_bytes());
        let count = add_buffer(&mut capture, 6, 4, 0x6000, Some(count_one));
        let mut move_info = Vec::new();
        move_info.extend_from_slice(&0x4000u64.to_le_bytes());
        let move_infos = add_buffer(&mut capture, 7, 8, 0x6100, Some(move_info));
        let mut move_dst = Vec::new();
        move_dst.extend_from_slice(&0x4100u64.to_le_bytes());
        let move_dst_addresses = add_buffer(&mut capture, 8, 8, 0x6200, Some(move_dst));
        let mut count_two = Vec::new();
        count_two.extend_from_slice(&1u32.to_le_bytes());
        let move_count = add_buffer(&mut capture, 9, 4, 0x6300, Some(count_two));
        let scratch = VulkanSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        };
        let build = Command::BuildClusterAccelerationStructure {
            build: ClusterBuild {
                max_acceleration_structure_count: 1,
                flags: 1,
                op_type: CLUSTER_OP_BUILD_TRIANGLE_CLUSTER,
                op_mode: lampas_model::vulkan::acceleration::CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS,
                input: cluster_input(106),
                dst_implicit: None,
                scratch,
                dst_addresses: mv::SbtRegion {
                    buffer: dst_addresses,
                    offset: 0,
                    stride: 8,
                    size: 8,
                },
                dst_sizes: mv::SbtRegion::default(),
                src_infos: mv::SbtRegion {
                    buffer: src_infos,
                    offset: 0,
                    stride: 64,
                    size: 64,
                },
                src_infos_count: Some(VulkanSlice {
                    buffer: count,
                    offset: 0,
                }),
                address_resolution_flags: 0,
            },
        };
        let moved = Command::BuildClusterAccelerationStructure {
            build: ClusterBuild {
                max_acceleration_structure_count: 1,
                flags: 1,
                op_type: CLUSTER_OP_MOVE_OBJECTS,
                op_mode: lampas_model::vulkan::acceleration::CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS,
                input: ClusterInput::MoveObjects {
                    kind: 1,
                    no_move_overlap: false,
                    max_moved_bytes: 256,
                },
                dst_implicit: None,
                scratch,
                dst_addresses: mv::SbtRegion {
                    buffer: move_dst_addresses,
                    offset: 0,
                    stride: 8,
                    size: 8,
                },
                dst_sizes: mv::SbtRegion::default(),
                src_infos: mv::SbtRegion {
                    buffer: move_infos,
                    offset: 0,
                    stride: 8,
                    size: 8,
                },
                src_infos_count: Some(VulkanSlice {
                    buffer: move_count,
                    offset: 0,
                }),
                address_resolution_flags: 0,
            },
        };
        capture
            .indirect_acceleration_layouts
            .insert((2, 0), mv::ExecutionLayout::default());
        capture
            .indirect_acceleration_layouts
            .insert((2, 1), mv::ExecutionLayout::default());
        submit_commands(&mut capture, vec![build, moved]);
        let frame = Frame::build(&capture, 0).unwrap();
        let scene = scene(&capture, &frame).unwrap();
        assert_eq!(scene.structures.len(), 2);
        assert_eq!(scene.structures[0].kind, StructureKind::Cluster);
        assert_eq!(
            scene.structures[0].key,
            StructureKey {
                id: destinations,
                offset: 0
            }
        );
        assert_eq!(scene.structures[0].geometries[0].triangles().len(), 1);
        assert_eq!(
            scene.structures[0].geometries[0].triangles()[0].vertices,
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(scene.structures[1].kind, StructureKind::Cluster);
        assert_eq!(
            scene.structures[1].key,
            StructureKey {
                id: destinations,
                offset: 0x100
            }
        );
        assert_eq!(
            scene.structures[1].source,
            Some(StructureKey {
                id: destinations,
                offset: 0
            })
        );
        assert_eq!(scene.structures[1].event, 2);
        assert_eq!(scene.structures[1].geometries[0].triangles().len(), 1);
        let report = crate::adapter::acceleration::report(&scene, Selection::default());
        assert!(
            report.contains("structure 4 offset 0 kind cluster"),
            "{report}"
        );
        assert!(
            report.contains("structure 4 offset 256 kind cluster"),
            "{report}"
        );
        assert!(report.contains("source 4@0"), "{report}");
        let path =
            std::env::temp_dir().join(format!("lampas-query-cluster-{}.obj", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let bytes =
            crate::adapter::acceleration::write_obj(&scene, Selection::default(), &path, true)
                .unwrap();
        let obj = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(bytes > 0);
        assert!(obj.contains("f 1 2 3"), "{obj}");
        assert!(obj.contains("f 4 5 6"), "{obj}");
    }

    #[test]
    fn vulkan_scene_decodes_partitioned_build_instances_and_translation() {
        let mut capture = FrameCapture::blank(GraphicsApi::Vulkan);
        let vertices = floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let vertex_buffer = add_buffer(&mut capture, 1, 36, 0x1000, Some(vertices));
        let blas = ObjectId::from_raw(20);
        capture.objects.insert(
            blas,
            None,
            String::new(),
            Object::AccelerationStructure(AccelerationStructure {
                kind: 1,
                flags: 0,
                size: 1024,
                device_address: 0x8000,
                backing: None,
                backing_offset: 0,
                nv: None,
            }),
        );
        let destination = add_buffer(&mut capture, 10, 512, 0x7000, None);
        let mut commands_data = Vec::new();
        commands_data.extend_from_slice(&0u32.to_le_bytes());
        commands_data.extend_from_slice(&2u32.to_le_bytes());
        commands_data.extend_from_slice(&0x7300u64.to_le_bytes());
        commands_data.extend_from_slice(&104u64.to_le_bytes());
        commands_data.extend_from_slice(&2u32.to_le_bytes());
        commands_data.extend_from_slice(&1u32.to_le_bytes());
        commands_data.extend_from_slice(&0x7400u64.to_le_bytes());
        commands_data.extend_from_slice(&0u64.to_le_bytes());
        let src_infos = add_buffer(&mut capture, 12, 48, 0x7200, Some(commands_data));
        let mut command_count = Vec::new();
        command_count.extend_from_slice(&2u32.to_le_bytes());
        let src_infos_count = add_buffer(&mut capture, 11, 4, 0x7100, Some(command_count));
        let mut args = vec![0u8; 208];
        for (slot, (translation, instance_id, partition)) in
            [((10.0f32, 20.0, 30.0), 5u32, 0u32), ((5.0, 6.0, 7.0), 6, 1)]
                .into_iter()
                .enumerate()
        {
            let base = slot * 104;
            let transform = [
                1.0f32,
                0.0,
                0.0,
                translation.0,
                0.0,
                1.0,
                0.0,
                translation.1,
                0.0,
                0.0,
                1.0,
                translation.2,
            ];
            for (index, value) in transform.iter().enumerate() {
                args[base + index * 4..base + index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            }
            args[base + 72..base + 76].copy_from_slice(&instance_id.to_le_bytes());
            args[base + 76..base + 80].copy_from_slice(&0xffu32.to_le_bytes());
            args[base + 80..base + 84].copy_from_slice(&7u32.to_le_bytes());
            args[base + 88..base + 92].copy_from_slice(&(slot as u32).to_le_bytes());
            args[base + 92..base + 96].copy_from_slice(&partition.to_le_bytes());
            let reference = 0x8000u64;
            args[base + 96..base + 104].copy_from_slice(&reference.to_le_bytes());
        }
        let arg_buffer = add_buffer(&mut capture, 13, 208, 0x7300, Some(args));
        let mut translation_data = Vec::new();
        translation_data.extend_from_slice(&0u32.to_le_bytes());
        for value in [1.0f32, 2.0, 3.0] {
            translation_data.extend_from_slice(&value.to_le_bytes());
        }
        let _translation = add_buffer(&mut capture, 14, 16, 0x7400, Some(translation_data));
        let depth_dummy = VulkanSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        };
        let blas_command = Command::BuildAccelerationStructures {
            builds: vec![mv::AccelerationStructureBuild {
                destination: blas,
                source: None,
                ty: 1,
                flags: 0,
                mode: 0,
                geometries: vec![BuildGeometry::Triangles {
                    flags: 1,
                    vertex: VulkanSlice {
                        buffer: vertex_buffer,
                        offset: 0,
                    },
                    vertex_format: 106,
                    vertex_stride: 12,
                    max_vertex: 2,
                    index: None,
                    index_type: 1_000_165_000,
                    transform: None,
                    micromap: None,
                }],
                ranges: BuildRanges::Direct(vec![BuildRange {
                    primitive_count: 1,
                    primitive_offset: 0,
                    first_vertex: 0,
                    transform_offset: 0,
                }]),
                scratch: depth_dummy,
            }],
        };
        let partition = Command::BuildPartitionedAccelerationStructures {
            build: PartitionedBuild {
                flags: 1,
                instance_count: 2,
                max_instance_per_partition_count: 1,
                partition_count: 2,
                max_instance_in_global_partition_count: 1,
                enable_partition_translation: true,
                source: None,
                destination: VulkanSlice {
                    buffer: destination,
                    offset: 0,
                },
                scratch: depth_dummy,
                src_infos: VulkanSlice {
                    buffer: src_infos,
                    offset: 0,
                },
                src_infos_count: VulkanSlice {
                    buffer: src_infos_count,
                    offset: 0,
                },
            },
        };
        capture
            .indirect_acceleration_layouts
            .insert((2, 1), mv::ExecutionLayout::default());
        submit_commands(&mut capture, vec![blas_command, partition]);
        let frame = Frame::build(&capture, 0).unwrap();
        let scene = scene(&capture, &frame).unwrap();
        assert_eq!(scene.structures.len(), 2);
        let top = scene
            .structures
            .iter()
            .find(|structure| structure.key.id == destination)
            .expect("partitioned top-level structure");
        assert_eq!(top.kind, StructureKind::TopLevel);
        assert_eq!(top.event, 2);
        assert_eq!(
            top.key,
            StructureKey {
                id: destination,
                offset: 0
            }
        );
        assert_eq!(top.instances.len(), 2);
        assert_eq!(top.instances[0].custom_index, 5);
        assert_eq!(top.instances[0].mask, 0xff);
        assert_eq!(top.instances[0].sbt_offset, 7);
        assert_eq!(top.instances[0].flags, 0);
        assert_eq!(
            top.instances[0].structure,
            Some(StructureKey {
                id: blas,
                offset: 0
            })
        );
        assert_eq!(top.instances[0].transform[0][3], 11.0);
        assert_eq!(top.instances[0].transform[1][3], 22.0);
        assert_eq!(top.instances[0].transform[2][3], 33.0);
        assert_eq!(
            top.instances[1].structure,
            Some(StructureKey {
                id: blas,
                offset: 0
            })
        );
        assert_eq!(top.instances[1].transform[0][3], 5.0);
        assert_eq!(top.instances[1].transform[1][3], 6.0);
        assert_eq!(top.instances[1].transform[2][3], 7.0);
        let report = crate::adapter::acceleration::report(&scene, Selection::default());
        assert!(
            report.contains("structure 10 offset 0 kind top flags 1 event 2"),
            "{report}"
        );
        assert!(report.contains("instance 0 blas 20@0"), "{report}");
        assert!(
            report.contains("transform 1,0,0,11,0,1,0,22,0,0,1,33"),
            "{report}"
        );
        let path =
            std::env::temp_dir().join(format!("lampas-query-partition-{}.obj", std::process::id()));
        let _ = std::fs::remove_file(&path);
        crate::adapter::acceleration::write_obj(&scene, Selection::default(), &path, true).unwrap();
        let obj = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(obj.contains("f 1 2 3"), "{obj}");
        assert!(obj.contains("v 11 22 33"), "{obj}");
        let _ = arg_buffer;
    }
}
