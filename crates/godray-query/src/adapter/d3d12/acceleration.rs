use std::collections::BTreeMap;
use std::path::Path;

use crate::acceleration::Error as AccelerationError;
use crate::acceleration::{
    AabbGeometryInput, AddressRange, BufferSlice, BufferStride, Contents, ExplicitInstance,
    GeometryInput, IndexBuffer, IndexFormat, Input, InstanceLayout, InstancesInput, OmmLinkage,
    Scene, StructureInput, StructureKey, StructureKind, TransformLayout, TriangleGeometryInput,
};
use godray_core::ObjectId;
use godray_direct3d::d3d12::Capture;
use godray_image::PixelFormat;
use godray_model::ContentStage;
use godray_model::d3d12 as md;

use crate::adapter::Error;
use crate::adapter::acceleration::Selection;

const ELEMENTS_LAYOUT_ARRAY_OF_POINTERS: u32 = 1;
const ACCELERATION_COPY_CLONE: u32 = 0;
const ACCELERATION_COPY_COMPACT: u32 = 1;
const DXGI_FORMAT_R8_UINT: u32 = 62;
const DXGI_FORMAT_R16_UINT: u32 = 57;
const DXGI_FORMAT_R32_UINT: u32 = 42;
const DXGI_FORMAT_UNKNOWN: u32 = 0;

struct FrameContents<'a> {
    capture: &'a Capture,
    frame: u32,
    buffers: &'a BTreeMap<ObjectId, Vec<u8>>,
}

impl Contents for FrameContents<'_> {
    fn buffer(&self, buffer: ObjectId) -> Option<&[u8]> {
        if let Some(data) = self.buffers.get(&buffer) {
            return Some(data);
        }
        self.capture
            .content(self.frame, buffer, ContentStage::End)
            .or_else(|| {
                self.capture
                    .content(self.frame, buffer, ContentStage::Start)
            })
    }
}
impl FrameContents<'_> {
    fn region(&self, buffer: ObjectId, offset: u64, size: u64) -> Result<&[u8], Error> {
        let data = self.buffer(buffer).ok_or({
            Error::AccelerationQuery(AccelerationError::MissingBufferContent { buffer })
        })?;
        let end = offset
            .checked_add(size)
            .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
        let len = data.len() as u64;
        if end > len {
            return Err(Error::AccelerationQuery(AccelerationError::BufferOverrun {
                buffer,
                offset,
                size,
                len,
            }));
        }
        Ok(&data[offset as usize..end as usize])
    }

    fn u32_at(&self, address: md::BufferAddress) -> Result<u32, Error> {
        let bytes = self.region(address.resource, address.offset, 4)?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
    }
}

fn index_format(format: u32) -> Result<IndexFormat, Error> {
    match format {
        DXGI_FORMAT_R8_UINT => Ok(IndexFormat::U8),
        DXGI_FORMAT_R16_UINT => Ok(IndexFormat::U16),
        DXGI_FORMAT_R32_UINT => Ok(IndexFormat::U32),
        other => Err(Error::AccelerationQuery(
            crate::acceleration::Error::UnsupportedIndexFormat { format: other },
        )),
    }
}

fn triangle_input(
    flags: u32,
    triangles: &md::TrianglesGeometry,
) -> Result<TriangleGeometryInput, Error> {
    let vertex_format = PixelFormat::from_dxgi_resource_code(triangles.vertex_format, false)
        .ok_or(Error::AccelerationQuery(
            crate::acceleration::Error::UnknownVertexFormat {
                format: triangles.vertex_format,
            },
        ))?;
    let index = match triangles.index_buffer {
        Some(address) => Some(IndexBuffer {
            slice: BufferSlice {
                buffer: address.resource,
                offset: address.offset,
            },
            format: index_format(triangles.index_format)?,
            stride: 0,
        }),
        None => None,
    };
    let primitive_count = if index.is_some() {
        triangles.index_count / 3
    } else {
        triangles.vertex_count / 3
    };
    Ok(TriangleGeometryInput {
        flags,
        vertices: triangles
            .vertex_buffer
            .map(|buffer| BufferStride {
                buffer: buffer.address.resource,
                offset: buffer.address.offset,
                stride: buffer.stride,
            })
            .into_iter()
            .collect(),
        vertex_format,
        index,
        transform: triangles.transform.map(|address| BufferSlice {
            buffer: address.resource,
            offset: address.offset,
        }),
        transform_layout: TransformLayout::RowMajor,
        primitive_count,
        primitive_offset: 0,
        first_vertex: 0,
        transform_offset: 0,
        indirect: false,
    })
}

fn geometry_input(geometry: &md::AccelerationStructureGeometry) -> Result<GeometryInput, Error> {
    match geometry {
        md::AccelerationStructureGeometry::Triangles { flags, triangles } => {
            Ok(GeometryInput::Triangles(triangle_input(*flags, triangles)?))
        }
        md::AccelerationStructureGeometry::Aabbs { flags, aabbs } => {
            Ok(GeometryInput::Aabbs(AabbGeometryInput {
                flags: *flags,
                aabbs: aabbs
                    .aabbs
                    .map(|buffer| BufferStride {
                        buffer: buffer.address.resource,
                        offset: buffer.address.offset,
                        stride: buffer.stride,
                    })
                    .into_iter()
                    .collect(),
                primitive_count: aabbs.count,
                primitive_offset: 0,
                indirect: false,
            }))
        }
        md::AccelerationStructureGeometry::OmmTriangles {
            flags,
            triangles,
            linkage,
        } => {
            let index = if linkage.index_format == DXGI_FORMAT_UNKNOWN {
                None
            } else {
                linkage
                    .index_buffer
                    .map(|buffer| -> Result<IndexBuffer, Error> {
                        Ok(IndexBuffer {
                            slice: BufferSlice {
                                buffer: buffer.address.resource,
                                offset: buffer.address.offset,
                            },
                            format: index_format(linkage.index_format)?,
                            stride: 0,
                        })
                    })
                    .transpose()?
            };
            let omm = OmmLinkage {
                index,
                index_format: linkage.index_format,
                base_location: linkage.base_location,
                array: linkage.array.map(|address| BufferSlice {
                    buffer: address.resource,
                    offset: address.offset,
                }),
            };
            Ok(GeometryInput::OmmTriangles {
                triangles: triangle_input(*flags, triangles)?,
                omm,
            })
        }
    }
}

fn structure_input(
    event: u32,
    key: StructureKey,
    build: &md::AccelerationStructureBuild,
) -> Result<StructureInput, Error> {
    let source = build.source.map(|address| StructureKey {
        id: address.resource,
        offset: address.offset,
    });
    match &build.inputs {
        md::AccelerationStructureInputs::TopLevel {
            flags,
            descs_layout,
            num_descs,
            instance_descs,
        } => {
            let data = match instance_descs {
                Some(address) => BufferSlice {
                    buffer: address.resource,
                    offset: address.offset,
                },
                None => BufferSlice {
                    buffer: ObjectId::NONE,
                    offset: 0,
                },
            };
            Ok(StructureInput {
                event,
                key,
                kind: StructureKind::TopLevel,
                flags: *flags,
                geometries: Vec::new(),
                instances: Some(InstancesInput {
                    data,
                    count: *num_descs,
                    primitive_offset: 0,
                    layout: if *descs_layout == ELEMENTS_LAYOUT_ARRAY_OF_POINTERS {
                        InstanceLayout::ArrayOfPointers
                    } else {
                        InstanceLayout::Vulkan
                    },
                    motion: None,
                    indirect: false,
                }),
                source,

                restored: false,
            })
        }
        md::AccelerationStructureInputs::BottomLevel {
            flags, geometries, ..
        } => {
            let mut converted = Vec::with_capacity(geometries.len());
            for geometry in geometries {
                converted.push(geometry_input(geometry)?);
            }
            Ok(StructureInput {
                event,
                key,
                kind: StructureKind::BottomLevel,
                flags: *flags,
                geometries: converted,
                instances: None,
                source,

                restored: false,
            })
        }
        md::AccelerationStructureInputs::OpacityMicromapArray { flags, .. } => Ok(StructureInput {
            event,
            key,
            kind: StructureKind::OpacityMicromap,
            flags: *flags,
            geometries: Vec::new(),
            instances: None,
            source,

            restored: false,
        }),
    }
}

fn d3d_le_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("two bytes"))
}

fn d3d_le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
}

fn d3d_le_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("eight bytes"))
}

fn d3d_le_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
}

fn invalid_rtas(message: impl Into<String>) -> Error {
    Error::AccelerationQuery(AccelerationError::InvalidStructure {
        id: ObjectId::NONE,
        offset: 0,
        message: message.into(),
    })
}

fn slice_at_address(address_space: &[AddressRange], address: u64) -> Option<BufferSlice> {
    if address == 0 {
        return None;
    }
    address_space
        .iter()
        .find(|range| address >= range.base && address - range.base < range.size)
        .map(|range| BufferSlice {
            buffer: range.resource,
            offset: address - range.base,
        })
}

fn key_at_address(address_space: &[AddressRange], address: u64) -> Option<StructureKey> {
    slice_at_address(address_space, address).map(|slice| StructureKey {
        id: slice.buffer,
        offset: slice.offset,
    })
}

fn d3d_cluster_vertex_format(code: u32) -> Option<PixelFormat> {
    Some(match code {
        1 => PixelFormat::R32G32Sfloat,
        2 => PixelFormat::R32G32B32Sfloat,
        3 => PixelFormat::R16G16Sfloat,
        4 => PixelFormat::R16G16B16Sfloat,
        5 => PixelFormat::R16G16Unorm,
        6 => PixelFormat::R16G16B16Unorm,
        7 => PixelFormat::R16G16Snorm,
        8 => PixelFormat::R16G16B16Snorm,
        9 => PixelFormat::R8G8Unorm,
        10 => PixelFormat::R8G8B8Unorm,
        11 => PixelFormat::R8G8Snorm,
        12 => PixelFormat::R8G8B8Snorm,
        _ => return None,
    })
}

fn d3d_cluster_index_format(code: u32) -> Result<IndexFormat, Error> {
    match code {
        1 => Ok(IndexFormat::U8),
        2 => Ok(IndexFormat::U16),
        4 => Ok(IndexFormat::U32),
        other => Err(Error::AccelerationQuery(
            AccelerationError::UnsupportedIndexFormat { format: other },
        )),
    }
}

struct D3dClusterTriangleSource {
    triangle_count: u32,
    vertex_stride: u64,
    index_stride: u64,
    vertex_buffer: u64,
    index_buffer: u64,
}

fn parse_d3d_cluster_triangle(entry: &[u8]) -> D3dClusterTriangleSource {
    D3dClusterTriangleSource {
        triangle_count: u32::from(d3d_le_u16(entry, 8)),
        vertex_stride: u64::from(d3d_le_u16(entry, 20)),
        index_stride: u64::from(d3d_le_u16(entry, 22)),
        vertex_buffer: d3d_le_u64(entry, 32),
        index_buffer: d3d_le_u64(entry, 40),
    }
}

fn d3d_cluster_index(
    address_space: &[AddressRange],
    key: StructureKey,
    source: &D3dClusterTriangleSource,
    index_format: IndexFormat,
) -> Result<Option<IndexBuffer>, Error> {
    if source.index_buffer == 0 {
        return Err(Error::AccelerationQuery(
            AccelerationError::MissingIndexBuffer {
                id: key.id,
                offset: key.offset,
                geometry: 0,
            },
        ));
    }
    let slice = slice_at_address(address_space, source.index_buffer).ok_or({
        Error::AccelerationQuery(AccelerationError::UnresolvedPointer {
            address: source.index_buffer,
        })
    })?;
    Ok(Some(IndexBuffer {
        slice,
        format: index_format,
        stride: source.index_stride,
    }))
}

fn d3d_cluster_geometry(
    address_space: &[AddressRange],
    source: &D3dClusterTriangleSource,
    vertex_format: Option<PixelFormat>,
    index_format: IndexFormat,
    key: StructureKey,
    unsupported: &'static str,
) -> Result<GeometryInput, Error> {
    let index = d3d_cluster_index(address_space, key, source, index_format)?;
    let Some(vertex_format) = vertex_format else {
        return Ok(GeometryInput::Unsupported {
            kind: unsupported,
            primitive_count: u64::from(source.triangle_count),
        });
    };
    let vertices = if source.vertex_buffer == 0 {
        None
    } else {
        let slice = slice_at_address(address_space, source.vertex_buffer).ok_or({
            Error::AccelerationQuery(AccelerationError::UnresolvedPointer {
                address: source.vertex_buffer,
            })
        })?;
        let stride = if source.vertex_stride == 0 {
            u64::from(vertex_format.block().bytes)
        } else {
            source.vertex_stride
        };
        Some(BufferStride {
            buffer: slice.buffer,
            offset: slice.offset,
            stride,
        })
    };
    match (vertices, index) {
        (Some(vertex), Some(index)) => Ok(GeometryInput::Triangles(TriangleGeometryInput {
            flags: 0,
            vertices: vec![vertex],
            vertex_format,
            index: Some(index),
            transform: None,
            transform_layout: TransformLayout::RowMajor,
            primitive_count: source.triangle_count,
            primitive_offset: 0,
            first_vertex: 0,
            transform_offset: 0,
            indirect: false,
        })),
        _ => Ok(GeometryInput::Unsupported {
            kind: unsupported,
            primitive_count: u64::from(source.triangle_count),
        }),
    }
}

#[derive(Clone)]
struct D3dClusterTemplateInfo {
    triangle_count: u32,
    index: Option<IndexBuffer>,
}

fn batched_mode(inputs: &md::RtAsOperationInputs) -> u32 {
    match inputs {
        md::RtAsOperationInputs::MoveClusterObjects { mode, .. }
        | md::RtAsOperationInputs::BuildBlasFromClas { mode, .. }
        | md::RtAsOperationInputs::BuildClasFromTriangles { mode, .. }
        | md::RtAsOperationInputs::BuildClusterTemplatesFromTriangles { mode, .. }
        | md::RtAsOperationInputs::InstantiateClusterTemplates { mode, .. } => *mode,
        md::RtAsOperationInputs::PartitionedTlas { .. } => 0,
    }
}

fn batched_flags(inputs: &md::RtAsOperationInputs) -> u32 {
    match inputs {
        md::RtAsOperationInputs::MoveClusterObjects { flags, .. }
        | md::RtAsOperationInputs::BuildBlasFromClas { flags, .. }
        | md::RtAsOperationInputs::BuildClasFromTriangles { flags, .. }
        | md::RtAsOperationInputs::BuildClusterTemplatesFromTriangles { flags, .. }
        | md::RtAsOperationInputs::InstantiateClusterTemplates { flags, .. }
        | md::RtAsOperationInputs::PartitionedTlas { flags, .. } => *flags,
    }
}

fn batched_max_arg_count(inputs: &md::RtAsOperationInputs) -> u32 {
    match inputs {
        md::RtAsOperationInputs::MoveClusterObjects { max_arg_count, .. }
        | md::RtAsOperationInputs::BuildBlasFromClas { max_arg_count, .. } => *max_arg_count,
        md::RtAsOperationInputs::BuildClasFromTriangles { cluster_limits, .. }
        | md::RtAsOperationInputs::BuildClusterTemplatesFromTriangles { cluster_limits, .. }
        | md::RtAsOperationInputs::InstantiateClusterTemplates { cluster_limits, .. } => {
            cluster_limits.max_arg_count
        }
        md::RtAsOperationInputs::PartitionedTlas { .. } => 0,
    }
}

fn batched_count(
    contents: &FrameContents<'_>,
    data: &md::RtAsBatchedOperationData,
    max_arg_count: u32,
) -> Result<u32, Error> {
    let count = match data.indirect_argument_array_size {
        Some(address) => contents.u32_at(address)?,
        None => max_arg_count,
    };
    Ok(count.min(max_arg_count))
}

fn batched_destination(
    contents: &FrameContents<'_>,
    data: &md::RtAsBatchedOperationData,
    index: u32,
    address_space: &[AddressRange],
) -> Result<Option<StructureKey>, Error> {
    let Some(array) = data.result_address_array else {
        return Ok(None);
    };
    let stride = if array.stride == 0 { 8 } else { array.stride };
    if stride < 8 {
        return Err(invalid_rtas(format!(
            "Direct3D 12 RTAS result address stride {stride} is smaller than 8 bytes"
        )));
    }
    let offset = array
        .address
        .offset
        .checked_add(
            u64::from(index)
                .checked_mul(stride)
                .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?,
        )
        .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
    let bytes = contents.region(array.address.resource, offset, 8)?;
    let address = u64::from_le_bytes(bytes.try_into().expect("eight bytes"));
    if address == 0 {
        return Ok(None);
    }
    let slice = slice_at_address(address_space, address)
        .ok_or({ Error::AccelerationQuery(AccelerationError::UnresolvedPointer { address }) })?;
    Ok(Some(StructureKey {
        id: slice.buffer,
        offset: slice.offset,
    }))
}

fn cluster_triangles_from_parts(
    triangle_count: u32,
    vertex_format: Option<PixelFormat>,
    vertices: Option<BufferStride>,
    index: Option<IndexBuffer>,
    unsupported: &'static str,
) -> GeometryInput {
    match (vertex_format, vertices, index) {
        (Some(vertex_format), Some(vertex), Some(index)) => {
            GeometryInput::Triangles(TriangleGeometryInput {
                flags: 0,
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
            })
        }
        _ => GeometryInput::Unsupported {
            kind: unsupported,
            primitive_count: u64::from(triangle_count),
        },
    }
}

fn batched_structures(
    contents: &FrameContents<'_>,
    address_space: &[AddressRange],
    event: u32,
    operation: &md::RtAsOperationDesc,
    templates: &BTreeMap<StructureKey, D3dClusterTemplateInfo>,
    latest: &BTreeMap<StructureKey, StructureInput>,
) -> Result<Vec<(StructureInput, Option<D3dClusterTemplateInfo>)>, Error> {
    let md::RtAsOperationData::Batched(data) = &operation.data else {
        return Ok(Vec::new());
    };
    if batched_mode(&operation.inputs) == 2 {
        return Ok(Vec::new());
    }
    let operation_type = operation.inputs.operation_type();
    let arg_size = match operation_type {
        0 => 8u64,
        1 => 16,
        2 => 80,
        3 => 96,
        4 => 32,
        _ => return Ok(Vec::new()),
    };
    let max_arg_count = batched_max_arg_count(&operation.inputs);
    let count = batched_count(contents, data, max_arg_count)?;
    if count == 0 {
        return Ok(Vec::new());
    }
    let Some(args) = data.indirect_argument_array else {
        return Ok(Vec::new());
    };
    let stride = if args.stride == 0 {
        arg_size
    } else {
        args.stride
    };
    if stride < arg_size {
        return Err(invalid_rtas(format!(
            "Direct3D 12 RTAS indirect argument stride {stride} is smaller than its {arg_size}-byte entry"
        )));
    }
    let flags = batched_flags(&operation.inputs);
    let mut out = Vec::new();
    for index in 0..count {
        let Some(key) = batched_destination(contents, data, index, address_space)? else {
            continue;
        };
        let offset = args
            .address
            .offset
            .checked_add(
                u64::from(index)
                    .checked_mul(stride)
                    .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?,
            )
            .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
        let entry = contents.region(args.address.resource, offset, arg_size)?;
        let mut template = None;
        let structure = match operation_type {
            0 => {
                let md::RtAsOperationInputs::MoveClusterObjects { move_type, .. } =
                    &operation.inputs
                else {
                    unreachable!("operation type matches inputs");
                };
                let address = d3d_le_u64(entry, 0);
                let source = key_at_address(address_space, address).ok_or({
                    Error::AccelerationQuery(AccelerationError::UnresolvedPointer { address })
                })?;
                let kind = match *move_type {
                    0 => StructureKind::ClusterBottomLevel,
                    1 => StructureKind::Cluster,
                    2 => StructureKind::ClusterTemplate,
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
                    flags,
                    geometries,
                    instances: None,
                    source: Some(source),

                    restored: false,
                }
            }
            1 => {
                let references = d3d_le_u32(entry, 0);
                let geometries = if references == 0 {
                    Vec::new()
                } else {
                    vec![GeometryInput::Unsupported {
                        kind: "cluster-references",
                        primitive_count: u64::from(references),
                    }]
                };
                StructureInput {
                    event,
                    key,
                    kind: StructureKind::ClusterBottomLevel,
                    flags,
                    geometries,
                    instances: None,
                    source: None,

                    restored: false,
                }
            }
            2 => {
                let md::RtAsOperationInputs::BuildClasFromTriangles {
                    vertex_format,
                    index_format,
                    ..
                } = &operation.inputs
                else {
                    unreachable!("operation type matches inputs");
                };
                let source = parse_d3d_cluster_triangle(entry);
                let format = d3d_cluster_vertex_format(*vertex_format);
                let index_fmt = d3d_cluster_index_format(*index_format)?;
                let geometry = d3d_cluster_geometry(
                    address_space,
                    &source,
                    format,
                    index_fmt,
                    key,
                    "cluster-triangles",
                )?;
                StructureInput {
                    event,
                    key,
                    kind: StructureKind::Cluster,
                    flags,
                    geometries: vec![geometry],
                    instances: None,
                    source: None,

                    restored: false,
                }
            }
            3 => {
                let md::RtAsOperationInputs::BuildClusterTemplatesFromTriangles {
                    vertex_hint_format,
                    index_format,
                    ..
                } = &operation.inputs
                else {
                    unreachable!("operation type matches inputs");
                };
                let source = parse_d3d_cluster_triangle(entry);
                let format = d3d_cluster_vertex_format(*vertex_hint_format);
                let index_fmt = d3d_cluster_index_format(*index_format)?;
                let index = d3d_cluster_index(address_space, key, &source, index_fmt)?;
                let geometry = d3d_cluster_geometry(
                    address_space,
                    &source,
                    format,
                    index_fmt,
                    key,
                    "cluster-template",
                )?;
                template = Some(D3dClusterTemplateInfo {
                    triangle_count: source.triangle_count,
                    index,
                });
                StructureInput {
                    event,
                    key,
                    kind: StructureKind::ClusterTemplate,
                    flags,
                    geometries: vec![geometry],
                    instances: None,
                    source: None,

                    restored: false,
                }
            }
            4 => {
                let md::RtAsOperationInputs::InstantiateClusterTemplates {
                    vertex_source_format,
                    ..
                } = &operation.inputs
                else {
                    unreachable!("operation type matches inputs");
                };
                let template_address = d3d_le_u64(entry, 8);
                let vertex_address = d3d_le_u64(entry, 16);
                let vertex_stride = d3d_le_u64(entry, 24);
                let template_key = key_at_address(address_space, template_address);
                let info = template_key.and_then(|key| templates.get(&key));
                let geometry = match info {
                    Some(info) => {
                        let format = d3d_cluster_vertex_format(*vertex_source_format);
                        let vertices = if vertex_address == 0 {
                            None
                        } else {
                            let slice = slice_at_address(address_space, vertex_address).ok_or({
                                Error::AccelerationQuery(AccelerationError::UnresolvedPointer {
                                    address: vertex_address,
                                })
                            })?;
                            let stride = if vertex_stride == 0 {
                                format.map_or(0, |format| u64::from(format.block().bytes))
                            } else {
                                vertex_stride
                            };
                            Some(BufferStride {
                                buffer: slice.buffer,
                                offset: slice.offset,
                                stride,
                            })
                        };
                        cluster_triangles_from_parts(
                            info.triangle_count,
                            format,
                            vertices,
                            info.index,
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
                    flags,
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

fn partitioned_tlas_structure_input(
    contents: &FrameContents<'_>,
    address_space: &[AddressRange],
    event: u32,
    operation: &md::RtAsOperationDesc,
) -> Result<Option<StructureInput>, Error> {
    let md::RtAsOperationInputs::PartitionedTlas { flags, .. } = &operation.inputs else {
        return Ok(None);
    };
    let md::RtAsOperationData::PartitionedTlas(data) = &operation.data else {
        return Ok(None);
    };
    let Some(destination) = data.destination else {
        return Ok(None);
    };
    let key = StructureKey {
        id: destination.resource,
        offset: destination.offset,
    };
    let operation_count = match data.indirect_operation_count {
        Some(address) => contents.u32_at(address)?,
        None => 0,
    };
    let mut writes: BTreeMap<u32, ExplicitInstance> = BTreeMap::new();
    let mut partitions: BTreeMap<u32, u32> = BTreeMap::new();
    let mut translations: BTreeMap<u32, [f32; 3]> = BTreeMap::new();
    if operation_count > 0 {
        let Some(operations) = data.indirect_operations else {
            return Err(invalid_rtas(
                "Direct3D 12 partitioned TLAS operation count is nonzero but operations are null",
            ));
        };
        let size = u64::from(operation_count)
            .checked_mul(24)
            .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
        let command_bytes = contents.region(operations.resource, operations.offset, size)?;
        for command_index in 0..operation_count as usize {
            let base = command_index * 24;
            let op_type = d3d_le_u32(command_bytes, base);
            let arg_count = d3d_le_u32(command_bytes, base + 4);
            let address = d3d_le_u64(command_bytes, base + 8);
            let stride_raw = d3d_le_u64(command_bytes, base + 16);
            let struct_size = match op_type {
                0 => 104u64,
                1 | 2 => 16,
                other => {
                    return Err(invalid_rtas(format!(
                        "Direct3D 12 partitioned TLAS operation type {other} is not modeled"
                    )));
                }
            };
            if arg_count == 0 || address == 0 {
                continue;
            }
            let slice = slice_at_address(address_space, address).ok_or({
                Error::AccelerationQuery(AccelerationError::UnresolvedPointer { address })
            })?;
            let stride = if stride_raw == 0 {
                struct_size
            } else {
                stride_raw
            };
            if stride < struct_size && arg_count > 1 {
                return Err(invalid_rtas(format!(
                    "Direct3D 12 partitioned TLAS argument stride {stride} is smaller than its {struct_size}-byte entry"
                )));
            }
            let size = stride
                .checked_mul(u64::from(arg_count - 1))
                .and_then(|value| value.checked_add(struct_size))
                .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
            let args = contents.region(slice.buffer, slice.offset, size)?;
            let stride = usize::try_from(stride)
                .map_err(|_| Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
            let struct_size = usize::try_from(struct_size)
                .map_err(|_| Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
            for arg_index in 0..arg_count as usize {
                let start = arg_index
                    .checked_mul(stride)
                    .ok_or(Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
                let entry = args.get(start..start + struct_size).ok_or({
                    invalid_rtas("Direct3D 12 partitioned TLAS argument array is truncated")
                })?;
                match op_type {
                    0 => {
                        let mut transform = [[0f32; 4]; 3];
                        for (row, values) in transform.iter_mut().enumerate() {
                            for (column, value) in values.iter_mut().enumerate() {
                                *value = d3d_le_f32(entry, (row * 4 + column) * 4);
                            }
                        }
                        let instance_index = d3d_le_u32(entry, 72);
                        partitions.insert(instance_index, d3d_le_u32(entry, 76));
                        writes.insert(
                            instance_index,
                            ExplicitInstance {
                                transform,
                                custom_index: d3d_le_u32(entry, 48),
                                mask: d3d_le_u32(entry, 52),
                                sbt_offset: d3d_le_u32(entry, 56),
                                flags: d3d_le_u32(entry, 60),
                                reference: d3d_le_u64(entry, 64),
                            },
                        );
                    }
                    1 => {
                        let instance_index = d3d_le_u32(entry, 0);
                        if let Some(instance) = writes.get_mut(&instance_index) {
                            instance.sbt_offset = d3d_le_u32(entry, 4);
                            instance.reference = d3d_le_u64(entry, 8);
                        }
                    }
                    2 => {
                        translations.insert(
                            d3d_le_u32(entry, 0),
                            [
                                d3d_le_f32(entry, 4),
                                d3d_le_f32(entry, 8),
                                d3d_le_f32(entry, 12),
                            ],
                        );
                    }
                    _ => unreachable!("operation type checked above"),
                }
            }
        }
    }
    if flags & 4 != 0 {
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
        .map_err(|_| Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
    Ok(Some(StructureInput {
        event,
        key,
        kind: StructureKind::TopLevel,
        flags: *flags,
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
        source: data.source.map(|address| StructureKey {
            id: address.resource,
            offset: address.offset,
        }),

        restored: false,
    }))
}

fn structure_address(capture: &Capture, key: StructureKey) -> Option<u64> {
    capture
        .buffer_addresses
        .get(&key.id)
        .and_then(|base| base.checked_add(key.offset))
}

fn copied_structure_input(
    event: u32,
    key: StructureKey,
    source: &StructureInput,
) -> StructureInput {
    StructureInput {
        event,
        key,
        kind: source.kind,
        flags: source.flags,
        geometries: source.geometries.clone(),
        instances: source.instances.clone(),
        source: Some(source.key),
        restored: source.restored,
    }
}

fn scene_input(
    capture: &Capture,
    frame: u32,
    buffers: &BTreeMap<ObjectId, Vec<u8>>,
) -> Result<Input, Error> {
    let mut input = Input {
        frame,
        ..Input::default()
    };
    for (id, resource) in &capture.resources {
        if let md::ResourceKind::Buffer { size } = resource.resource.kind
            && let Some(&base) = capture.buffer_addresses.get(id)
            && size > 0
        {
            input.address_space.push(AddressRange {
                base,
                size,
                resource: *id,
            });
        }
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return Ok(input);
    };
    let contents = FrameContents {
        capture,
        frame,
        buffers,
    };
    let mut latest: BTreeMap<StructureKey, StructureInput> = BTreeMap::new();
    let mut templates: BTreeMap<StructureKey, D3dClusterTemplateInfo> = BTreeMap::new();
    let mut structures: BTreeMap<StructureKey, Vec<StructureInput>> = BTreeMap::new();
    let mut frame_keys: std::collections::BTreeSet<StructureKey> =
        std::collections::BTreeSet::new();
    for command in entry.commands() {
        match command {
            md::Command::BuildRaytracingAccelerationStructure { build } => {
                frame_keys.insert(StructureKey {
                    id: build.destination.resource,
                    offset: build.destination.offset,
                });
            }
            md::Command::CopyRaytracingAccelerationStructure { copy }
                if matches!(
                    copy.mode,
                    ACCELERATION_COPY_CLONE | ACCELERATION_COPY_COMPACT
                ) =>
            {
                frame_keys.insert(StructureKey {
                    id: copy.destination.resource,
                    offset: copy.destination.offset,
                });
            }
            _ => {}
        }
    }
    for command in capture.acceleration_prestate.iter() {
        match command {
            md::Command::BuildRaytracingAccelerationStructure { build } => {
                let key = StructureKey {
                    id: build.destination.resource,
                    offset: build.destination.offset,
                };
                if let Some(address) = structure_address(capture, key) {
                    input.references.insert(address, key);
                }
                if frame_keys.contains(&key) {
                    continue;
                }
                let structure = structure_input(0, key, build)?;
                latest.insert(key, structure.clone());
                structures.entry(key).or_default().push(structure);
            }
            md::Command::CopyRaytracingAccelerationStructure { copy }
                if matches!(
                    copy.mode,
                    ACCELERATION_COPY_CLONE | ACCELERATION_COPY_COMPACT
                ) =>
            {
                let key = StructureKey {
                    id: copy.destination.resource,
                    offset: copy.destination.offset,
                };
                if let Some(address) = structure_address(capture, key) {
                    input.references.insert(address, key);
                }
                if frame_keys.contains(&key) {
                    continue;
                }
                let source = StructureKey {
                    id: copy.source.resource,
                    offset: copy.source.offset,
                };
                let Some(source_input) = latest.get(&source).cloned() else {
                    continue;
                };
                let structure = copied_structure_input(0, key, &source_input);
                latest.insert(key, structure.clone());
                structures.entry(key).or_default().push(structure);
            }
            _ => {}
        }
    }
    for (index, command) in entry.commands().enumerate() {
        let event = u32::try_from(index + 1)
            .map_err(|_| Error::AccelerationQuery(AccelerationError::OffsetOverflow))?;
        match command {
            md::Command::BuildRaytracingAccelerationStructure { build } => {
                let key = StructureKey {
                    id: build.destination.resource,
                    offset: build.destination.offset,
                };
                if let Some(address) = structure_address(capture, key) {
                    input.references.insert(address, key);
                }
                let structure = structure_input(event, key, build)?;
                latest.insert(key, structure.clone());
                structures.entry(key).or_default().push(structure);
            }
            md::Command::CopyRaytracingAccelerationStructure { copy }
                if matches!(
                    copy.mode,
                    ACCELERATION_COPY_CLONE | ACCELERATION_COPY_COMPACT
                ) =>
            {
                let key = StructureKey {
                    id: copy.destination.resource,
                    offset: copy.destination.offset,
                };
                if let Some(address) = structure_address(capture, key) {
                    input.references.insert(address, key);
                }
                let source = StructureKey {
                    id: copy.source.resource,
                    offset: copy.source.offset,
                };
                let Some(source_input) = latest.get(&source).cloned() else {
                    continue;
                };
                let structure = copied_structure_input(event, key, &source_input);
                latest.insert(key, structure.clone());
                structures.entry(key).or_default().push(structure);
            }
            md::Command::ExecuteIndirectRtasOperations { operations, .. } => {
                for operation in operations {
                    if matches!(
                        operation.inputs,
                        md::RtAsOperationInputs::PartitionedTlas { .. }
                    ) {
                        if let Some(structure) = partitioned_tlas_structure_input(
                            &contents,
                            &input.address_space,
                            event,
                            operation,
                        )? {
                            latest.insert(structure.key, structure.clone());
                            structures.entry(structure.key).or_default().push(structure);
                        }
                    } else {
                        for (structure, template) in batched_structures(
                            &contents,
                            &input.address_space,
                            event,
                            operation,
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
            }
            _ => {}
        }
    }
    if let Some(entries) = capture.acceleration_contents.get(&frame) {
        for entry in entries {
            let key = StructureKey {
                id: entry.resource,
                offset: entry.offset,
            };
            if latest.contains_key(&key) {
                continue;
            }
            if let Some(address) = structure_address(capture, key) {
                input.references.insert(address, key);
            }
            let structure = StructureInput {
                event: 0,
                key,
                kind: StructureKind::BottomLevel,
                flags: 0,
                geometries: Vec::new(),
                instances: None,
                source: None,
                restored: true,
            };
            latest.insert(key, structure.clone());
            structures.entry(key).or_default().push(structure);
        }
    }
    input.structures = structures.into_values().flatten().collect();
    Ok(input)
}

pub fn scene_with_buffers(
    capture: &Capture,
    frame: u32,
    buffers: &BTreeMap<ObjectId, Vec<u8>>,
) -> Result<Scene, Error> {
    let input = scene_input(capture, frame, buffers)?;
    let contents = FrameContents {
        capture,
        frame,
        buffers,
    };
    Ok(input.decode(&contents)?)
}

pub fn scene(capture: &Capture, frame: u32) -> Result<Scene, Error> {
    scene_with_buffers(capture, frame, &BTreeMap::new())
}

pub fn acceleration_text_with_buffers(
    capture: &Capture,
    frame: u32,
    buffers: &BTreeMap<ObjectId, Vec<u8>>,
    event: Option<u32>,
    id: Option<u32>,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    let scene = scene_with_buffers(capture, frame, buffers)?;
    crate::adapter::acceleration::finish(&scene, Selection { event, id }, out, force)
}

pub fn acceleration_text(
    capture: &Capture,
    frame: u32,
    event: Option<u32>,
    id: Option<u32>,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    acceleration_text_with_buffers(capture, frame, &BTreeMap::new(), event, id, out, force)
}

pub fn acceleration_json(
    capture: &Capture,
    frame: u32,
    event: Option<u32>,
    id: Option<u32>,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    let scene = scene(capture, frame)?;
    crate::adapter::acceleration::finish_json(&scene, Selection { event, id }, out, force)
}

pub fn overlap_text_with_buffers(
    capture: &Capture,
    frame: u32,
    buffers: &BTreeMap<ObjectId, Vec<u8>>,
    event: Option<u32>,
    resource: Option<u32>,
    limit: usize,
) -> Result<String, Error> {
    let scene = scene_with_buffers(capture, frame, buffers)?;
    Ok(crate::overlap::text(&crate::overlap::analyze(
        &scene, event, resource, limit,
    )))
}

pub fn overlap_text(
    capture: &Capture,
    frame: u32,
    event: Option<u32>,
    resource: Option<u32>,
    limit: usize,
) -> Result<String, Error> {
    overlap_text_with_buffers(capture, frame, &BTreeMap::new(), event, resource, limit)
}
