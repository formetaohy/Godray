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
use godray_core::ObjectId;
use godray_image::PixelFormat;
use godray_model::vulkan::acceleration::{
    ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR, ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR,
    ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX, ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR,
    ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR, CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL,
    CLUSTER_OP_BUILD_TRIANGLE_CLUSTER, CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE,
    CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES, CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER,
    CLUSTER_OP_MODE_COMPUTE_SIZES, CLUSTER_OP_MOVE_OBJECTS,
};
use godray_model::vulkan::{
    AccelerationStructureBuild, BufferSlice as VulkanSlice, BuildGeometry, BuildRanges,
    ClusterBuild, ClusterInput, Command, MicromapBuild, MicromapGeometry, Object, PartitionedBuild,
};
use godray_vulkan::frame::{Capture, Frame};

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
            godray_model::vulkan::Content::Buffer { data, .. } => Some(data),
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
        restored: false,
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
        restored: false,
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

                    restored: false,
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

                    restored: false,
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

                    restored: false,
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

                    restored: false,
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

        restored: false,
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
    for (structure, chain) in &capture.acceleration_builds {
        if chain.is_empty() || capture.objects.get(*structure).is_none() {
            continue;
        }
        let key = StructureKey {
            id: *structure,
            offset: 0,
        };
        if latest.contains_key(&key) {
            continue;
        }
        let Some(build) = chain.last() else {
            continue;
        };
        let structure = structure_input(capture, 0, build)?;
        latest.insert(structure.key, structure.clone());
        structures.entry(structure.key).or_default().push(structure);
    }
    input.structures = structures.into_values().flatten().collect();
    for structure in &mut input.structures {
        if structure.event != 0 {
            continue;
        }
        let probe = Input {
            frame: input.frame,
            structures: vec![structure.clone()],
            address_space: input.address_space.clone(),
            references: input.references.clone(),
        };
        match probe.decode(&contents) {
            Ok(_) => {}
            Err(
                crate::acceleration::Error::MissingBufferContent { .. }
                | crate::acceleration::Error::BufferOverrun { .. },
            ) => {
                structure.restored = true;
                structure.geometries.clear();
                structure.instances = None;
            }
            Err(error) => return Err(acceleration_error(error)),
        }
    }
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

pub fn overlap_text(
    capture: &mut Capture,
    path: &Path,
    frame: &Frame,
    event: Option<u32>,
    resource: Option<u32>,
    limit: usize,
) -> Result<String, Error> {
    capture.attach_content(path, |candidate, _, _| candidate == frame.frame)?;
    let scene = scene(capture, frame)?;
    Ok(crate::overlap::text(&crate::overlap::analyze(
        &scene, event, resource, limit,
    )))
}
