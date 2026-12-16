use std::path::Path;

use lampas_core::ObjectId;
use lampas_image::PixelFormat;
use lampas_metal::file::Capture;
use lampas_model::ContentStage;
use lampas_model::metal as md;

use crate::acceleration::{
    AabbGeometryInput, BufferSlice, BufferStride, Contents, GeometryInput, IndexBuffer,
    IndexFormat, Input, InstanceLayout, InstancesInput, Scene, StructureInput, StructureKey,
    StructureKind, TransformLayout, TriangleGeometryInput,
};

use crate::adapter::Error;
use crate::adapter::acceleration::Selection;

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

fn acceleration_error(error: crate::acceleration::Error) -> Error {
    Error::AccelerationQuery(error)
}

fn matrix_layout(code: u32) -> Result<TransformLayout, Error> {
    match code {
        md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR => Ok(TransformLayout::ColumnMajor),
        md::acceleration::MATRIX_LAYOUT_ROW_MAJOR => Ok(TransformLayout::RowMajor),
        other => Err(acceleration_error(
            crate::acceleration::Error::UnsupportedTransformLayout { layout: other },
        )),
    }
}

fn index_format(code: u32) -> Result<IndexFormat, Error> {
    match code {
        md::acceleration::INDEX_TYPE_UINT16 => Ok(IndexFormat::U16),
        md::acceleration::INDEX_TYPE_UINT32 => Ok(IndexFormat::U32),
        other => Err(acceleration_error(
            crate::acceleration::Error::UnsupportedIndexFormat { format: other },
        )),
    }
}

fn vertex_format(code: u32) -> Option<PixelFormat> {
    Some(match code {
        1 | 4 => PixelFormat::R8G8Uint,
        2 | 5 => PixelFormat::R8G8B8Uint,
        3 | 6 => PixelFormat::R8G8B8A8Uint,
        7 => PixelFormat::R8G8Unorm,
        8 => PixelFormat::R8G8B8Unorm,
        9 => PixelFormat::R8G8B8A8Unorm,
        10 => PixelFormat::R8G8Snorm,
        11 => PixelFormat::R8G8B8Snorm,
        12 => PixelFormat::R8G8B8A8Snorm,
        13 => PixelFormat::R16G16Uint,
        14 => PixelFormat::R16G16B16Uint,
        15 => PixelFormat::R16G16B16A16Uint,
        16 => PixelFormat::R16G16Sint,
        17 => PixelFormat::R16G16B16Sint,
        18 => PixelFormat::R16G16B16A16Sint,
        19 => PixelFormat::R16G16Unorm,
        20 => PixelFormat::R16G16B16Unorm,
        21 => PixelFormat::R16G16B16A16Unorm,
        22 => PixelFormat::R16G16Snorm,
        23 => PixelFormat::R16G16B16Snorm,
        24 => PixelFormat::R16G16B16A16Snorm,
        25 => PixelFormat::R16G16Sfloat,
        26 => PixelFormat::R16G16B16Sfloat,
        27 => PixelFormat::R16G16B16A16Sfloat,
        28 => PixelFormat::R32Sfloat,
        29 => PixelFormat::R32G32Sfloat,
        30 => PixelFormat::R32G32B32Sfloat,
        31 => PixelFormat::R32G32B32A32Sfloat,
        32 => PixelFormat::R32Sint,
        33 => PixelFormat::R32G32Sint,
        34 => PixelFormat::R32G32B32Sint,
        35 => PixelFormat::R32G32B32A32Sint,
        36 => PixelFormat::R32Uint,
        37 => PixelFormat::R32G32Uint,
        38 => PixelFormat::R32G32B32Uint,
        39 => PixelFormat::R32G32B32A32Uint,
        42 => PixelFormat::B8G8R8A8Unorm,
        45 => PixelFormat::R8Uint,
        46 => PixelFormat::R8Sint,
        47 => PixelFormat::R8Unorm,
        48 => PixelFormat::R8Snorm,
        49 => PixelFormat::R16Uint,
        50 => PixelFormat::R16Sint,
        51 => PixelFormat::R16Unorm,
        52 => PixelFormat::R16Snorm,
        53 => PixelFormat::R16Sfloat,
        54 => PixelFormat::B10G11R11UfloatPack32,
        55 => PixelFormat::E5B9G9R9UfloatPack32,
        _ => return None,
    })
}

fn slice(slice: md::BufferSlice) -> BufferSlice {
    BufferSlice {
        buffer: slice.buffer,
        offset: slice.offset,
    }
}

fn geometry_input(geometry: &md::GeometryDescriptor) -> Result<GeometryInput, Error> {
    let mut flags = 0u32;
    if geometry.opaque {
        flags |= 1;
    }
    if !geometry.allow_duplicate_intersection_function_invocation {
        flags |= 2;
    }
    match &geometry.geometry {
        md::GeometryKind::Triangles(triangles) => {
            let format = vertex_format(triangles.vertex_format).ok_or_else(|| {
                acceleration_error(crate::acceleration::Error::UnknownVertexFormat {
                    format: triangles.vertex_format,
                })
            })?;
            let stride = if triangles.vertex_stride == 0 {
                md::acceleration::vertex_format_size(triangles.vertex_format).unwrap_or(0)
            } else {
                triangles.vertex_stride
            };
            let vertex = triangles.vertex_buffer.map(|vertex| BufferStride {
                buffer: vertex.buffer,
                offset: vertex.offset,
                stride,
            });
            let index = match triangles.index_buffer {
                Some(index) => Some(IndexBuffer {
                    slice: slice(index),
                    format: index_format(triangles.index_type)?,
                }),
                None => None,
            };
            let primitive_count = u32::try_from(triangles.triangle_count)
                .map_err(|_| acceleration_error(crate::acceleration::Error::OffsetOverflow))?;
            Ok(GeometryInput::Triangles(TriangleGeometryInput {
                flags,
                vertex,
                vertex_format: format,
                index,
                transform: triangles.transformation_matrix.map(slice),
                transform_layout: matrix_layout(triangles.transformation_matrix_layout)?,
                primitive_count,
                primitive_offset: 0,
                first_vertex: 0,
                transform_offset: 0,
                indirect: false,
            }))
        }
        md::GeometryKind::BoundingBoxes(boxes) => Ok(GeometryInput::Aabbs(AabbGeometryInput {
            flags,
            aabbs: boxes.bounding_box_buffer.map(|bounds| BufferStride {
                buffer: bounds.buffer,
                offset: bounds.offset,
                stride: boxes.stride,
            }),
            primitive_count: boxes.count,
            primitive_offset: 0,
            indirect: false,
        })),
    }
}

fn structure_input(
    event: u32,
    key: StructureKey,
    descriptor: &md::AccelerationStructureDescriptor,
    source: Option<StructureKey>,
) -> Result<StructureInput, Error> {
    match descriptor {
        md::AccelerationStructureDescriptor::Primitive(primitive) => {
            if primitive.motion_keyframe_count != 1 {
                return Err(acceleration_error(
                    crate::acceleration::Error::UnsupportedGeometry {
                        kind: "motion",
                        primitives: 0,
                    },
                ));
            }
            let mut geometries = Vec::with_capacity(primitive.geometries.len());
            for geometry in &primitive.geometries {
                geometries.push(geometry_input(geometry)?);
            }
            Ok(StructureInput {
                event,
                key,
                kind: StructureKind::BottomLevel,
                flags: u32::try_from(primitive.usage).unwrap_or(u32::MAX),
                geometries,
                instances: None,
                source,
            })
        }
        md::AccelerationStructureDescriptor::Instance(instance) => {
            let count = u32::try_from(instance.instance_count)
                .map_err(|_| acceleration_error(crate::acceleration::Error::OffsetOverflow))?;
            let layout = InstanceLayout::Metal {
                descriptor_type: instance.instance_descriptor_type,
                stride: instance.instance_descriptor_stride,
                transform_layout: matrix_layout(instance.transformation_matrix_layout)?,
                structures: instance.instanced_acceleration_structures.clone(),
            };
            let data = instance
                .instance_descriptor_buffer
                .map(slice)
                .unwrap_or(BufferSlice {
                    buffer: ObjectId::NONE,
                    offset: 0,
                });
            Ok(StructureInput {
                event,
                key,
                kind: StructureKind::TopLevel,
                flags: u32::try_from(instance.usage).unwrap_or(u32::MAX),
                geometries: Vec::new(),
                instances: Some(InstancesInput {
                    data,
                    count,
                    primitive_offset: 0,
                    layout,
                    indirect: false,
                }),
                source,
            })
        }
    }
}

fn scene_input(capture: &Capture, frame: u32) -> Result<Input, Error> {
    let mut input = Input {
        frame,
        ..Input::default()
    };
    let Some(entry) = capture.frames.get(&frame) else {
        return Ok(input);
    };
    let mut structures = Vec::new();
    for (index, command) in entry.commands.iter().enumerate() {
        let event = u32::try_from(index + 1)
            .map_err(|_| acceleration_error(crate::acceleration::Error::OffsetOverflow))?;
        match command {
            md::Command::BuildAccelerationStructure {
                destination,
                descriptor,
                ..
            } => {
                let key = StructureKey {
                    id: *destination,
                    offset: 0,
                };
                structures.push(structure_input(event, key, descriptor, None)?);
            }
            md::Command::RefitAccelerationStructure {
                source,
                descriptor,
                destination,
                ..
            } => {
                let source_key = StructureKey {
                    id: *source,
                    offset: 0,
                };
                let key = destination.map_or(source_key, |destination| StructureKey {
                    id: destination,
                    offset: 0,
                });
                structures.push(structure_input(event, key, descriptor, Some(source_key))?);
            }
            _ => {}
        }
    }
    input.structures = structures;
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
