use std::collections::BTreeMap;
use std::path::Path;

use crate::acceleration::{
    AabbGeometryInput, AddressRange, BufferSlice, BufferStride, Contents, GeometryInput,
    IndexBuffer, IndexFormat, Input, InstanceLayout, InstancesInput, OmmLinkage, Scene,
    StructureInput, StructureKey, StructureKind, TransformLayout, TriangleGeometryInput,
};
use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_image::PixelFormat;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::adapter::Error;
use crate::adapter::acceleration::Selection;

const ELEMENTS_LAYOUT_ARRAY_OF_POINTERS: u32 = 1;
const DXGI_FORMAT_R8_UINT: u32 = 62;
const DXGI_FORMAT_R16_UINT: u32 = 57;
const DXGI_FORMAT_R32_UINT: u32 = 42;
const DXGI_FORMAT_UNKNOWN: u32 = 0;

struct FrameContents<'a> {
    capture: &'a Capture,
    frame: u32,
}

impl Contents for FrameContents<'_> {
    fn buffer(&self, buffer: ObjectId) -> Option<&[u8]> {
        self.capture
            .content(self.frame, buffer, ContentStage::End)
            .or_else(|| {
                self.capture
                    .content(self.frame, buffer, ContentStage::Start)
            })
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
        }),
    }
}

fn scene_input(capture: &Capture, frame: u32) -> Result<Input, Error> {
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
    let mut structures: BTreeMap<StructureKey, Vec<StructureInput>> = BTreeMap::new();
    for (index, command) in entry.commands().enumerate() {
        let md::Command::BuildRaytracingAccelerationStructure { build } = command else {
            continue;
        };
        let key = StructureKey {
            id: build.destination.resource,
            offset: build.destination.offset,
        };
        if let Some(base) = capture.buffer_addresses.get(&key.id)
            && let Some(address) = base.checked_add(key.offset)
        {
            input.references.insert(address, key);
        }
        let event = u32::try_from(index + 1)
            .map_err(|_| Error::AccelerationQuery(crate::acceleration::Error::OffsetOverflow))?;
        structures
            .entry(key)
            .or_default()
            .push(structure_input(event, key, build)?);
    }
    input.structures = structures.into_values().flatten().collect();
    Ok(input)
}

pub fn scene(capture: &Capture, frame: u32) -> Result<Scene, Error> {
    let input = scene_input(capture, frame)?;
    let contents = FrameContents { capture, frame };
    Ok(input.decode(&contents)?)
}

pub fn acceleration_text(
    capture: &Capture,
    frame: u32,
    event: Option<u32>,
    id: Option<u32>,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    let scene = scene(capture, frame)?;
    crate::adapter::acceleration::finish(&scene, Selection { event, id }, out, force)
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
