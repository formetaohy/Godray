use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::acceleration::{
    AabbGeometryInput, AddressRange, BufferSlice, BufferStride, Contents,
    DenseGeometryFormatTrianglesGeometryInput, GeometryInput, IndexBuffer, IndexFormat, Input,
    InstanceLayout, InstancesInput, LinearSweptSpheresGeometryInput, OmmLinkage, Scene,
    SpheresGeometryInput, StructureInput, StructureKey, StructureKind, TransformLayout,
    TriangleGeometryInput,
};
use lampas_core::ObjectId;
use lampas_frame::{Capture, Frame};
use lampas_image::PixelFormat;
use lampas_model::vulkan::acceleration::{
    ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR, ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR,
    ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX, ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR,
    ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR,
};
use lampas_model::vulkan::{
    AccelerationStructureBuild, BufferSlice as VulkanSlice, BuildGeometry, BuildRanges, Command,
    MicromapBuild, MicromapGeometry, Object,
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

fn acceleration_error(error: crate::acceleration::Error) -> Error {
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
                let format = PixelFormat::from_vulkan_code(*vertex_format).ok_or_else(|| {
                    acceleration_error(crate::acceleration::Error::UnknownVertexFormat {
                        format: *vertex_format,
                    })
                })?;
                let index = if *index_type == INDEX_TYPE_NONE {
                    None
                } else {
                    let format = index_format(*index_type)?;
                    let index_slice = index_buffer.ok_or_else(|| {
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
                let vertex_format =
                    PixelFormat::from_vulkan_code(*vertex_format).ok_or_else(|| {
                        acceleration_error(crate::acceleration::Error::UnknownVertexFormat {
                            format: *vertex_format,
                        })
                    })?;
                let radius_format =
                    PixelFormat::from_vulkan_code(*radius_format).ok_or_else(|| {
                        acceleration_error(crate::acceleration::Error::UnknownRadiusFormat {
                            format: *radius_format,
                        })
                    })?;
                let index = if *index_type == INDEX_TYPE_NONE {
                    None
                } else {
                    let format = index_format(*index_type)?;
                    let index_slice = index_buffer.ok_or_else(|| {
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
                let vertex_format =
                    PixelFormat::from_vulkan_code(*vertex_format).ok_or_else(|| {
                        acceleration_error(crate::acceleration::Error::UnknownVertexFormat {
                            format: *vertex_format,
                        })
                    })?;
                let radius_format =
                    PixelFormat::from_vulkan_code(*radius_format).ok_or_else(|| {
                        acceleration_error(crate::acceleration::Error::UnknownRadiusFormat {
                            format: *radius_format,
                        })
                    })?;
                let index = if *index_type == INDEX_TYPE_NONE {
                    None
                } else {
                    let format = index_format(*index_type)?;
                    let index_slice = index_buffer.ok_or_else(|| {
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
    let mut structures: BTreeMap<StructureKey, Vec<StructureInput>> = BTreeMap::new();
    for event in &frame.events {
        let Some(command) = event.command else {
            continue;
        };
        if let Some(batch) = builds.get(&command) {
            for build in batch {
                let structure = structure_input(capture, event.id.raw(), build)?;
                structures.entry(structure.key).or_default().push(structure);
            }
        }
        if let Some(batch) = micromaps.get(&command) {
            for build in batch {
                let structure = micromap_structure_input(event.id.raw(), build);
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
}
