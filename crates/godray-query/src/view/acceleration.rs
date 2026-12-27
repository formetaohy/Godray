use serde::Serialize;

use crate::acceleration::{
    Aabbs, BufferSlice, BufferStride, DenseGeometryFormatTriangles, Geometry, IndexBuffer,
    Instance, InstanceMotion, LinearSweptSpheres, OmmLinkage, Scene, Spheres, Structure,
    StructureKey, Triangles,
};
use crate::adapter::acceleration::Selection;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AccelerationKeyView {
    pub id: u32,
    pub offset: u64,
}

impl From<StructureKey> for AccelerationKeyView {
    fn from(key: StructureKey) -> Self {
        Self {
            id: key.id.raw(),
            offset: key.offset,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AccelerationSliceView {
    pub buffer: u32,
    pub offset: u64,
}

impl From<BufferSlice> for AccelerationSliceView {
    fn from(slice: BufferSlice) -> Self {
        Self {
            buffer: slice.buffer.raw(),
            offset: slice.offset,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AccelerationStrideView {
    pub buffer: u32,
    pub offset: u64,
    pub stride: u64,
}

impl From<BufferStride> for AccelerationStrideView {
    fn from(value: BufferStride) -> Self {
        Self {
            buffer: value.buffer.raw(),
            offset: value.offset,
            stride: value.stride,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AccelerationIndexView {
    pub buffer: u32,
    pub offset: u64,
    pub format: &'static str,
}

impl From<IndexBuffer> for AccelerationIndexView {
    fn from(index: IndexBuffer) -> Self {
        Self {
            buffer: index.slice.buffer.raw(),
            offset: index.slice.offset,
            format: index.format.name(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccelerationOmmView {
    pub indices: Option<AccelerationIndexView>,
    pub index_format: String,
    pub base_location: u32,
    pub array: Option<AccelerationSliceView>,
}

impl From<&OmmLinkage> for AccelerationOmmView {
    fn from(omm: &OmmLinkage) -> Self {
        Self {
            indices: omm.index.map(Into::into),
            index_format: match omm.index {
                Some(index) => index.format.name().to_owned(),
                None => format!("{:#x}", omm.index_format),
            },
            base_location: omm.base_location,
            array: omm.array.map(Into::into),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccelerationGeometryView {
    pub index: usize,
    pub kind: String,
    pub flags: u32,
    pub primitives: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertices: Option<Vec<AccelerationStrideView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertex_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stride: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indices: Option<AccelerationIndexView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primitive_offset: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_vertex: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<AccelerationSliceView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indirect: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyframes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub omm: Option<AccelerationOmmView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Vec<AccelerationStrideView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<AccelerationStrideView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_stride: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexing_mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_caps_mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<AccelerationSliceView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_vertices: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_primitive_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_geometry_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoded: Option<u64>,
}

impl AccelerationGeometryView {
    fn triangles(index: usize, triangles: &Triangles) -> Self {
        let stride = triangles.vertices.first().map_or(0, |vertex| vertex.stride);
        let transform = triangles.transform.map(|mut transform| {
            transform.offset = transform
                .offset
                .saturating_add(u64::from(triangles.transform_offset));
            transform.into()
        });
        Self {
            index,
            kind: if triangles.omm.is_some() {
                "omm-triangles".to_owned()
            } else {
                "triangles".to_owned()
            },
            flags: triangles.flags,
            primitives: u64::from(triangles.primitive_count),
            vertices: Some(triangles.vertices.iter().copied().map(Into::into).collect()),
            vertex_format: Some(triangles.vertex_format.bare_name().to_owned()),
            stride: Some(stride),
            indices: triangles.index.map(Into::into),
            primitive_offset: Some(triangles.primitive_offset),
            first_vertex: Some(triangles.first_vertex),
            transform,
            indirect: Some(triangles.indirect),
            keyframes: Some(triangles.keyframes.len()),
            omm: triangles.omm.as_ref().map(Into::into),
            bounds: None,
            radius: None,
            radius_format: None,
            index_stride: None,
            indexing_mode: None,
            end_caps_mode: None,
            data: None,
            data_size: None,
            num_vertices: None,
            max_primitive_index: None,
            max_geometry_index: None,
            format: None,
            decoded: None,
        }
    }

    fn aabbs(index: usize, aabbs: &Aabbs) -> Self {
        let stride = aabbs.aabbs.first().map_or(0, |bounds| bounds.stride);
        Self {
            index,
            kind: "aabbs".to_owned(),
            flags: aabbs.flags,
            primitives: aabbs.primitive_count,
            vertices: None,
            vertex_format: None,
            stride: Some(stride),
            indices: None,
            primitive_offset: Some(aabbs.primitive_offset),
            first_vertex: None,
            transform: None,
            indirect: Some(aabbs.indirect),
            keyframes: Some(aabbs.keyframes.len()),
            omm: None,
            bounds: Some(aabbs.aabbs.iter().copied().map(Into::into).collect()),
            radius: None,
            radius_format: None,
            index_stride: None,
            indexing_mode: None,
            end_caps_mode: None,
            data: None,
            data_size: None,
            num_vertices: None,
            max_primitive_index: None,
            max_geometry_index: None,
            format: None,
            decoded: None,
        }
    }

    fn spheres(index: usize, spheres: &Spheres) -> Self {
        Self {
            index,
            kind: "spheres".to_owned(),
            flags: spheres.flags,
            primitives: u64::from(spheres.primitive_count),
            vertices: Some(vec![spheres.vertices.into()]),
            vertex_format: Some(spheres.vertex_format.bare_name().to_owned()),
            stride: Some(spheres.vertices.stride),
            indices: spheres.index.map(Into::into),
            primitive_offset: Some(spheres.primitive_offset),
            first_vertex: Some(spheres.first_vertex),
            transform: None,
            indirect: Some(spheres.indirect),
            keyframes: Some(spheres.keyframes.len()),
            omm: None,
            bounds: None,
            radius: Some(spheres.radius.into()),
            radius_format: Some(spheres.radius_format.bare_name().to_owned()),
            index_stride: Some(spheres.index_stride),
            indexing_mode: None,
            end_caps_mode: None,
            data: None,
            data_size: None,
            num_vertices: None,
            max_primitive_index: None,
            max_geometry_index: None,
            format: None,
            decoded: None,
        }
    }

    fn linear_swept_spheres(index: usize, spheres: &LinearSweptSpheres) -> Self {
        Self {
            index,
            kind: "linear-swept-spheres".to_owned(),
            flags: spheres.flags,
            primitives: u64::from(spheres.primitive_count),
            vertices: Some(vec![spheres.vertices.into()]),
            vertex_format: Some(spheres.vertex_format.bare_name().to_owned()),
            stride: Some(spheres.vertices.stride),
            indices: spheres.index.map(Into::into),
            primitive_offset: Some(spheres.primitive_offset),
            first_vertex: Some(spheres.first_vertex),
            transform: None,
            indirect: Some(spheres.indirect),
            keyframes: Some(spheres.keyframes.len()),
            omm: None,
            bounds: None,
            radius: Some(spheres.radius.into()),
            radius_format: Some(spheres.radius_format.bare_name().to_owned()),
            index_stride: Some(spheres.index_stride),
            indexing_mode: Some(crate::acceleration::lss_indexing_mode_name(
                spheres.indexing_mode,
            )),
            end_caps_mode: Some(crate::acceleration::lss_end_caps_mode_name(
                spheres.end_caps_mode,
            )),
            data: None,
            data_size: None,
            num_vertices: None,
            max_primitive_index: None,
            max_geometry_index: None,
            format: None,
            decoded: None,
        }
    }

    fn dense_geometry_format_triangles(
        index: usize,
        triangles: &DenseGeometryFormatTriangles,
    ) -> Self {
        Self {
            index,
            kind: "dense-geometry-format-triangles".to_owned(),
            flags: triangles.flags,
            primitives: u64::from(triangles.num_triangles),
            vertices: None,
            vertex_format: None,
            stride: None,
            indices: None,
            primitive_offset: None,
            first_vertex: None,
            transform: None,
            indirect: None,
            keyframes: Some(triangles.keyframes.len()),
            omm: None,
            bounds: None,
            radius: None,
            radius_format: None,
            index_stride: None,
            indexing_mode: None,
            end_caps_mode: None,
            data: Some(triangles.compressed_data.into()),
            data_size: Some(triangles.data_size),
            num_vertices: Some(triangles.num_vertices),
            max_primitive_index: Some(triangles.max_primitive_index),
            max_geometry_index: Some(triangles.max_geometry_index),
            format: Some(crate::acceleration::dense_geometry_format_name(
                triangles.format,
            )),
            decoded: Some(triangles.triangles().len() as u64),
        }
    }
}

impl From<(usize, &Geometry)> for AccelerationGeometryView {
    fn from((index, geometry): (usize, &Geometry)) -> Self {
        match geometry {
            Geometry::Triangles(triangles) => Self::triangles(index, triangles),
            Geometry::Aabbs(aabbs) => Self::aabbs(index, aabbs),
            Geometry::Spheres(spheres) => Self::spheres(index, spheres),
            Geometry::LinearSweptSpheres(spheres) => Self::linear_swept_spheres(index, spheres),
            Geometry::DenseGeometryFormatTriangles(triangles) => {
                Self::dense_geometry_format_triangles(index, triangles)
            }
            Geometry::Unsupported {
                kind,
                primitive_count,
            } => Self {
                index,
                kind: (*kind).to_owned(),
                flags: 0,
                primitives: *primitive_count,
                vertices: None,
                vertex_format: None,
                stride: None,
                indices: None,
                primitive_offset: None,
                first_vertex: None,
                transform: None,
                indirect: None,
                keyframes: None,
                omm: None,
                bounds: None,
                radius: None,
                radius_format: None,
                index_stride: None,
                indexing_mode: None,
                end_caps_mode: None,
                data: None,
                data_size: None,
                num_vertices: None,
                max_primitive_index: None,
                max_geometry_index: None,
                format: None,
                decoded: Some(0),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccelerationMotionView {
    pub transforms: usize,
    pub start_time: f32,
    pub end_time: f32,
    pub start_border_mode: u32,
    pub end_border_mode: u32,
    pub matrices: Vec<[[f32; 4]; 3]>,
}

impl From<&InstanceMotion> for AccelerationMotionView {
    fn from(motion: &InstanceMotion) -> Self {
        Self {
            transforms: motion.transforms.len(),
            start_time: motion.start_time,
            end_time: motion.end_time,
            start_border_mode: motion.start_border_mode,
            end_border_mode: motion.end_border_mode,
            matrices: motion.transforms.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccelerationInstanceView {
    pub index: usize,
    pub blas: Option<AccelerationKeyView>,
    pub reference: String,
    pub transform: [[f32; 4]; 3],
    pub mask: u32,
    pub custom_index: u32,
    pub sbt_offset: u32,
    pub flags: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub motion: Option<AccelerationMotionView>,
}

impl From<(usize, &Instance)> for AccelerationInstanceView {
    fn from((index, instance): (usize, &Instance)) -> Self {
        Self {
            index,
            blas: instance.structure.map(Into::into),
            reference: match instance.structure {
                Some(key) => format!("{}@{}", key.id.raw(), key.offset),
                None => format!("unresolved:0x{:x}", instance.reference),
            },
            transform: instance.transform,
            mask: instance.mask,
            custom_index: instance.custom_index,
            sbt_offset: instance.sbt_offset,
            flags: instance.flags,
            motion: instance.motion.as_ref().map(Into::into),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccelerationStructureView {
    pub id: u32,
    pub offset: u64,
    pub kind: &'static str,
    pub flags: u32,
    pub event: u32,
    pub geometries: usize,
    pub instances: usize,
    pub primitives: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<AccelerationKeyView>,
    pub restored: bool,
    pub geometry: Vec<AccelerationGeometryView>,
    pub instance: Vec<AccelerationInstanceView>,
}

impl From<&Structure> for AccelerationStructureView {
    fn from(structure: &Structure) -> Self {
        Self {
            id: structure.key.id.raw(),
            offset: structure.key.offset,
            kind: structure.kind.name(),
            flags: structure.flags,
            event: structure.event,
            geometries: structure.geometries.len(),
            instances: structure.instances.len(),
            primitives: structure
                .geometries
                .iter()
                .map(Geometry::primitive_count)
                .sum(),
            source: structure.source.map(Into::into),
            restored: structure.restored,
            geometry: structure
                .geometries
                .iter()
                .enumerate()
                .map(Into::into)
                .collect(),
            instance: structure
                .instances
                .iter()
                .enumerate()
                .map(Into::into)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccelerationExportView {
    pub path: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccelerationView {
    pub frame: u32,
    pub structures: Vec<AccelerationStructureView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export: Option<AccelerationExportView>,
}

impl AccelerationView {
    pub fn new(scene: &Scene, selection: Selection) -> Self {
        let structures = scene
            .structures
            .iter()
            .filter(|structure| selection.matches(structure))
            .map(Into::into)
            .collect();
        Self {
            frame: scene.frame,
            structures,
            export: None,
        }
    }

    pub fn with_export(mut self, path: &std::path::Path, bytes: u64) -> Self {
        self.export = Some(AccelerationExportView {
            path: path.display().to_string(),
            bytes,
        });
        self
    }
}
