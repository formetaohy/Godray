use std::fmt::Write as _;
use std::path::Path;

use crate::acceleration::{BufferSlice, Geometry, Instance, Scene, Structure, StructureKind};

use crate::adapter::Error;

#[derive(Clone, Copy, Debug, Default)]
pub struct Selection {
    pub event: Option<u32>,
    pub id: Option<u32>,
}

impl Selection {
    pub(crate) fn matches(self, structure: &Structure) -> bool {
        self.event.is_none_or(|event| structure.event == event)
            && self.id.is_none_or(|id| structure.key.id.raw() == id)
    }
}

fn slice(slice: Option<BufferSlice>) -> String {
    match slice {
        Some(slice) => format!("{}@{}", slice.buffer.raw(), slice.offset),
        None => "-".to_owned(),
    }
}

fn triangle_count(structure: &Structure) -> u64 {
    structure
        .geometries
        .iter()
        .map(Geometry::primitive_count)
        .sum()
}

pub fn report(scene: &Scene, selection: Selection) -> String {
    let selected: Vec<&Structure> = scene
        .structures
        .iter()
        .filter(|structure| selection.matches(structure))
        .collect();
    let mut out = format!("frame {} structures {}\n", scene.frame, selected.len());
    for structure in selected {
        let _ = writeln!(
            out,
            "structure {} offset {} kind {} flags {} event {} geometries {} instances {} primitives {}",
            structure.key.id.raw(),
            structure.key.offset,
            structure.kind.name(),
            structure.flags,
            structure.event,
            structure.geometries.len(),
            structure.instances.len(),
            triangle_count(structure),
        );
        if structure.restored {
            let _ = writeln!(
                out,
                "structure {} restored from captured backing content",
                structure.key.id.raw()
            );
        }
        if let Some(source) = structure.source {
            let _ = writeln!(out, "source {}@{}", source.id.raw(), source.offset);
        }
        for (index, geometry) in structure.geometries.iter().enumerate() {
            match geometry {
                Geometry::Triangles(triangles) => {
                    let vertices = if triangles.vertices.is_empty() {
                        "-".to_owned()
                    } else {
                        triangles
                            .vertices
                            .iter()
                            .map(|vertex| format!("{}@{}", vertex.buffer.raw(), vertex.offset))
                            .collect::<Vec<_>>()
                            .join(",")
                    };
                    let stride = triangles.vertices.first().map_or(0, |vertex| vertex.stride);
                    let (indices, index_format) = match triangles.index {
                        Some(index) => (
                            format!("{}@{}", index.slice.buffer.raw(), index.slice.offset),
                            index.format.name(),
                        ),
                        None => ("-".to_owned(), "-"),
                    };
                    let transform = match triangles.transform {
                        Some(mut transform) => {
                            transform.offset = transform
                                .offset
                                .saturating_add(u64::from(triangles.transform_offset));
                            slice(Some(transform))
                        }
                        None => "-".to_owned(),
                    };
                    let kind = if triangles.omm.is_some() {
                        "omm-triangles"
                    } else {
                        "triangles"
                    };
                    let _ = writeln!(
                        out,
                        "geometry {index} {kind} flags {} primitives {} vertices {vertices} format {} stride {stride} indices {indices} index-format {index_format} primitive-offset {} first-vertex {} transform {transform} indirect {} keyframes {}",
                        triangles.flags,
                        triangles.primitive_count,
                        triangles.vertex_format.bare_name(),
                        triangles.primitive_offset,
                        triangles.first_vertex,
                        u8::from(triangles.indirect),
                        triangles.keyframes.len(),
                    );
                    if let Some(omm) = &triangles.omm {
                        let omm_indices = match omm.index {
                            Some(index) => {
                                format!("{}@{}", index.slice.buffer.raw(), index.slice.offset)
                            }
                            None => "-".to_owned(),
                        };
                        let omm_format = match omm.index {
                            Some(index) => index.format.name().to_owned(),
                            None => format!("{:#x}", omm.index_format),
                        };
                        let _ = writeln!(
                            out,
                            "geometry {index} omm indices {omm_indices} index-format {omm_format} base {} array {}",
                            omm.base_location,
                            slice(omm.array),
                        );
                    }
                }
                Geometry::Aabbs(aabbs) => {
                    let bounds = if aabbs.aabbs.is_empty() {
                        "-".to_owned()
                    } else {
                        aabbs
                            .aabbs
                            .iter()
                            .map(|bounds| format!("{}@{}", bounds.buffer.raw(), bounds.offset))
                            .collect::<Vec<_>>()
                            .join(",")
                    };
                    let stride = aabbs.aabbs.first().map_or(0, |bounds| bounds.stride);
                    let _ = writeln!(
                        out,
                        "geometry {index} aabbs flags {} primitives {} bounds {bounds} stride {stride} primitive-offset {} indirect {} keyframes {}",
                        aabbs.flags,
                        aabbs.primitive_count,
                        aabbs.primitive_offset,
                        u8::from(aabbs.indirect),
                        aabbs.keyframes.len(),
                    );
                }
                Geometry::Spheres(spheres) => {
                    let (indices, index_format) = match spheres.index {
                        Some(index) => (
                            format!("{}@{}", index.slice.buffer.raw(), index.slice.offset),
                            index.format.name().to_owned(),
                        ),
                        None => ("-".to_owned(), "-".to_owned()),
                    };
                    let _ = writeln!(
                        out,
                        "geometry {index} spheres flags {} primitives {} vertices {}@{} format {} stride {} radius {}@{} radius-format {} radius-stride {} indices {indices} index-format {index_format} index-stride {} primitive-offset {} first-vertex {} indirect {} keyframes {}",
                        spheres.flags,
                        spheres.primitive_count,
                        spheres.vertices.buffer.raw(),
                        spheres.vertices.offset,
                        spheres.vertex_format.bare_name(),
                        spheres.vertices.stride,
                        spheres.radius.buffer.raw(),
                        spheres.radius.offset,
                        spheres.radius_format.bare_name(),
                        spheres.radius.stride,
                        spheres.index_stride,
                        spheres.primitive_offset,
                        spheres.first_vertex,
                        u8::from(spheres.indirect),
                        spheres.keyframes.len(),
                    );
                }
                Geometry::LinearSweptSpheres(spheres) => {
                    let (indices, index_format) = match spheres.index {
                        Some(index) => (
                            format!("{}@{}", index.slice.buffer.raw(), index.slice.offset),
                            index.format.name().to_owned(),
                        ),
                        None => ("-".to_owned(), "-".to_owned()),
                    };
                    let _ = writeln!(
                        out,
                        "geometry {index} linear-swept-spheres flags {} primitives {} vertices {}@{} format {} stride {} radius {}@{} radius-format {} radius-stride {} indices {indices} index-format {index_format} index-stride {} indexing-mode {} end-caps {} primitive-offset {} first-vertex {} indirect {} keyframes {}",
                        spheres.flags,
                        spheres.primitive_count,
                        spheres.vertices.buffer.raw(),
                        spheres.vertices.offset,
                        spheres.vertex_format.bare_name(),
                        spheres.vertices.stride,
                        spheres.radius.buffer.raw(),
                        spheres.radius.offset,
                        spheres.radius_format.bare_name(),
                        spheres.radius.stride,
                        spheres.index_stride,
                        crate::acceleration::lss_indexing_mode_name(spheres.indexing_mode),
                        crate::acceleration::lss_end_caps_mode_name(spheres.end_caps_mode),
                        spheres.primitive_offset,
                        spheres.first_vertex,
                        u8::from(spheres.indirect),
                        spheres.keyframes.len(),
                    );
                }
                Geometry::DenseGeometryFormatTriangles(triangles) => {
                    let _ = writeln!(
                        out,
                        "geometry {index} dense-geometry-format-triangles flags {} primitives {} data {}@{} data-size {} vertices {} max-primitive-index {} max-geometry-index {} format {} decoded {}",
                        triangles.flags,
                        triangles.num_triangles,
                        triangles.compressed_data.buffer.raw(),
                        triangles.compressed_data.offset,
                        triangles.data_size,
                        triangles.num_vertices,
                        triangles.max_primitive_index,
                        triangles.max_geometry_index,
                        crate::acceleration::dense_geometry_format_name(triangles.format),
                        triangles.triangles().len(),
                    );
                }
                Geometry::Unsupported {
                    kind,
                    primitive_count,
                } => {
                    let _ = writeln!(
                        out,
                        "geometry {index} {kind} primitives {primitive_count} decoded 0"
                    );
                }
            }
        }
        for (index, instance) in structure.instances.iter().enumerate() {
            let reference = match instance.structure {
                Some(key) => format!("{}@{}", key.id.raw(), key.offset),
                None => format!("unresolved:0x{:x}", instance.reference),
            };
            let transform: Vec<String> = instance
                .transform
                .iter()
                .flatten()
                .map(|value| value.to_string())
                .collect();
            let mut line = format!(
                "instance {index} blas {reference} transform {} mask {} custom {} sbt {} flags {}",
                transform.join(","),
                instance.mask,
                instance.custom_index,
                instance.sbt_offset,
                instance.flags,
            );
            if let Some(motion) = &instance.motion {
                let _ = write!(
                    line,
                    " motion-keyframes {} motion-range {} {} {} {}",
                    motion.transforms.len(),
                    motion.start_time,
                    motion.end_time,
                    motion.start_border_mode,
                    motion.end_border_mode,
                );
            }
            let _ = writeln!(out, "{line}");
        }
    }
    out
}

fn decimal(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        crate::adapter::format::decimal(value, 6)
    }
}

type Matrix = [[f64; 4]; 3];

fn identity() -> Matrix {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

fn to_matrix(matrix: &[[f32; 4]; 3]) -> Matrix {
    matrix.map(|row| row.map(f64::from))
}

fn compose(parent: &Matrix, child: &Matrix) -> Matrix {
    let mut result = [[0.0f64; 4]; 3];
    for (row, values) in result.iter_mut().enumerate() {
        for (column, value) in values.iter_mut().enumerate() {
            if column == 3 {
                *value = parent[row][0] * child[0][3]
                    + parent[row][1] * child[1][3]
                    + parent[row][2] * child[2][3]
                    + parent[row][3];
            } else {
                *value = parent[row][0] * child[0][column]
                    + parent[row][1] * child[1][column]
                    + parent[row][2] * child[2][column];
            }
        }
    }
    result
}

fn world(matrix: &Matrix, point: [f32; 3]) -> [f64; 3] {
    let x = f64::from(point[0]);
    let y = f64::from(point[1]);
    let z = f64::from(point[2]);
    let apply = |row: [f64; 4]| row[0] * x + row[1] * y + row[2] * z + row[3];
    [apply(matrix[0]), apply(matrix[1]), apply(matrix[2])]
}

fn write_triangle(
    out: &mut String,
    first: usize,
    triangle: [[f32; 3]; 3],
    transform: Option<&Matrix>,
) {
    for vertex in triangle {
        let position = match transform {
            Some(matrix) => world(matrix, vertex),
            None => [
                f64::from(vertex[0]),
                f64::from(vertex[1]),
                f64::from(vertex[2]),
            ],
        };
        let _ = writeln!(
            out,
            "v {} {} {}",
            decimal(position[0]),
            decimal(position[1]),
            decimal(position[2])
        );
    }
    let _ = writeln!(out, "f {} {} {}", first, first + 1, first + 2);
}

fn instance_transforms(instance: &Instance) -> Vec<Matrix> {
    match &instance.motion {
        Some(motion) if !motion.transforms.is_empty() => {
            motion.transforms.iter().map(to_matrix).collect()
        }
        _ => vec![to_matrix(&instance.transform)],
    }
}

fn write_instances(
    scene: &Scene,
    out: &mut String,
    structure: &Structure,
    transform: &Matrix,
    path: &str,
    depth: u8,
    first: &mut usize,
) -> Result<(), Error> {
    for (instance_index, instance) in structure.instances.iter().enumerate() {
        let Some(key) = instance.structure else {
            return Err(Error::AccelerationInstanceReference {
                reference: instance.reference,
            });
        };
        let Some(reference) = scene.structure(key) else {
            return Err(Error::AccelerationReferencedStructure {
                id: key.id.raw(),
                offset: key.offset,
            });
        };
        let transforms = instance_transforms(instance);
        for (transform_index, instance_transform) in transforms.iter().enumerate() {
            let combined = compose(transform, instance_transform);
            let suffix = if transforms.len() > 1 {
                format!("_motion_{transform_index}")
            } else {
                String::new()
            };
            match reference.kind {
                StructureKind::BottomLevel
                | StructureKind::Cluster
                | StructureKind::ClusterTemplate
                | StructureKind::ClusterBottomLevel => {
                    let inner_path = format!(
                        "{path}_instance_{instance_index}_blas_{}_{}{suffix}",
                        key.id.raw(),
                        key.offset
                    );
                    for (geometry_index, geometry) in reference.geometries.iter().enumerate() {
                        let keyframes = geometry.triangle_keyframes();
                        if keyframes.is_empty() {
                            continue;
                        }
                        for (keyframe_index, triangles) in keyframes.iter().enumerate() {
                            let _ = if keyframes.len() > 1 {
                                writeln!(
                                    out,
                                    "o {inner_path}_geometry_{geometry_index}_keyframe_{keyframe_index}"
                                )
                            } else {
                                writeln!(out, "o {inner_path}_geometry_{geometry_index}")
                            };
                            for triangle in triangles {
                                write_triangle(out, *first, triangle.vertices, Some(&combined));
                                *first += 3;
                            }
                        }
                    }
                }
                StructureKind::MidLevel => {
                    if depth >= 2 {
                        return Err(Error::AccelerationInstanceDepth {
                            id: key.id.raw(),
                            offset: key.offset,
                        });
                    }
                    let nested = format!(
                        "{path}_instance_{instance_index}_mid_{}_{}{suffix}",
                        key.id.raw(),
                        key.offset
                    );
                    write_instances(scene, out, reference, &combined, &nested, depth + 1, first)?;
                }
                StructureKind::TopLevel | StructureKind::OpacityMicromap => {
                    return Err(Error::AccelerationReferencedStructure {
                        id: key.id.raw(),
                        offset: key.offset,
                    });
                }
            }
        }
    }
    Ok(())
}

pub fn write_obj(
    scene: &Scene,
    selection: Selection,
    path: &Path,
    force: bool,
) -> Result<u64, Error> {
    let selected: Vec<&Structure> = scene
        .structures
        .iter()
        .filter(|structure| selection.matches(structure))
        .collect();
    let top_level: Vec<&Structure> = selected
        .iter()
        .copied()
        .filter(|structure| structure.kind == StructureKind::TopLevel)
        .collect();
    let mut out = String::new();
    let mut first = 1usize;
    if top_level.is_empty() {
        for structure in selected {
            let root = format!(
                "structure_{}_{}",
                structure.key.id.raw(),
                structure.key.offset
            );
            match structure.kind {
                StructureKind::BottomLevel
                | StructureKind::Cluster
                | StructureKind::ClusterTemplate
                | StructureKind::ClusterBottomLevel => {
                    for (geometry_index, geometry) in structure.geometries.iter().enumerate() {
                        let keyframes = geometry.triangle_keyframes();
                        if keyframes.is_empty() {
                            continue;
                        }
                        for (keyframe_index, triangles) in keyframes.iter().enumerate() {
                            if keyframes.len() > 1 {
                                let _ = writeln!(
                                    out,
                                    "o {root}_geometry_{geometry_index}_keyframe_{keyframe_index}"
                                );
                            } else {
                                let _ = writeln!(out, "o {root}_geometry_{geometry_index}");
                            }
                            for triangle in triangles {
                                write_triangle(&mut out, first, triangle.vertices, None);
                                first += 3;
                            }
                        }
                    }
                }
                StructureKind::TopLevel | StructureKind::MidLevel => write_instances(
                    scene,
                    &mut out,
                    structure,
                    &identity(),
                    &root,
                    0,
                    &mut first,
                )?,
                StructureKind::OpacityMicromap => {}
            }
        }
    } else {
        for structure in top_level {
            let root = format!(
                "structure_{}_{}",
                structure.key.id.raw(),
                structure.key.offset
            );
            write_instances(
                scene,
                &mut out,
                structure,
                &identity(),
                &root,
                0,
                &mut first,
            )?;
        }
    }
    crate::adapter::io::write_file(path, out.as_bytes(), force)?;
    Ok(out.len() as u64)
}

pub fn finish(
    scene: &Scene,
    selection: Selection,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    let mut text = report(scene, selection);
    if let Some(path) = out {
        let bytes = write_obj(scene, selection, path, force)?;
        let _ = writeln!(
            text,
            "wrote {} {} obj",
            path.display(),
            crate::adapter::format::bytes(bytes)
        );
    }
    Ok(text)
}

pub fn finish_json(
    scene: &Scene,
    selection: Selection,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    let mut view = crate::view::AccelerationView::new(scene, selection);
    if let Some(path) = out {
        let bytes = write_obj(scene, selection, path, force)?;
        view = view.with_export(path, bytes);
    }
    Ok(crate::serde_support::json(&view)?)
}
