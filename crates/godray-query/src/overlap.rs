use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::acceleration::{Geometry, Instance, Scene, Structure, StructureKey, StructureKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    fn point(point: [f64; 3]) -> Option<Self> {
        point.iter().all(|value| value.is_finite()).then_some(Self {
            min: point,
            max: point,
        })
    }

    fn union(&mut self, other: Self) {
        for axis in 0..3 {
            self.min[axis] = self.min[axis].min(other.min[axis]);
            self.max[axis] = self.max[axis].max(other.max[axis]);
        }
    }

    fn intersects(self, other: Self) -> Option<Self> {
        let mut min = [0.0; 3];
        let mut max = [0.0; 3];
        for axis in 0..3 {
            min[axis] = self.min[axis].max(other.min[axis]);
            max[axis] = self.max[axis].min(other.max[axis]);
            if min[axis] > max[axis] {
                return None;
            }
        }
        Some(Self { min, max })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    pub tlas: u32,
    pub tlas_offset: u64,
    pub instance: usize,
    pub reason: &'static str,
    pub reference: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pair {
    pub tlas: u32,
    pub tlas_offset: u64,
    pub first: usize,
    pub second: usize,
    pub first_blas: u32,
    pub first_blas_offset: u64,
    pub second_blas: u32,
    pub second_blas_offset: u64,
    pub intersection: Bounds,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub frame: u32,
    pub structures: usize,
    pub instances: usize,
    pub total_pairs: usize,
    pub issues: Vec<Issue>,
    pub pairs: Vec<Pair>,
}

#[derive(Clone, Copy)]
struct Matrix([[f64; 4]; 3]);

fn matrix(matrix: [[f32; 4]; 3]) -> Option<Matrix> {
    let mut out = [[0.0f64; 4]; 3];
    for row in 0..3 {
        for column in 0..4 {
            let value = f64::from(matrix[row][column]);
            if !value.is_finite() {
                return None;
            }
            out[row][column] = value;
        }
    }
    Some(Matrix(out))
}

fn compose(parent: Matrix, child: Matrix) -> Matrix {
    let mut result = [[0.0f64; 4]; 3];
    for (row, values) in result.iter_mut().enumerate() {
        for (column, value) in values.iter_mut().enumerate() {
            if column == 3 {
                *value = parent.0[row][0] * child.0[0][3]
                    + parent.0[row][1] * child.0[1][3]
                    + parent.0[row][2] * child.0[2][3]
                    + parent.0[row][3];
            } else {
                *value = parent.0[row][0] * child.0[0][column]
                    + parent.0[row][1] * child.0[1][column]
                    + parent.0[row][2] * child.0[2][column];
            }
        }
    }
    Matrix(result)
}

fn apply(matrix: Matrix, point: [f64; 3]) -> [f64; 3] {
    let transform =
        |row: [f64; 4]| row[0] * point[0] + row[1] * point[1] + row[2] * point[2] + row[3];
    [
        transform(matrix.0[0]),
        transform(matrix.0[1]),
        transform(matrix.0[2]),
    ]
}

fn transform_bounds(bounds: Bounds, matrix: Matrix) -> Option<Bounds> {
    let mut out: Option<Bounds> = None;
    for x in [bounds.min[0], bounds.max[0]] {
        for y in [bounds.min[1], bounds.max[1]] {
            for z in [bounds.min[2], bounds.max[2]] {
                let corner = Bounds::point(apply(matrix, [x, y, z]))?;
                match out.as_mut() {
                    Some(current) => current.union(corner),
                    None => out = Some(corner),
                }
            }
        }
    }
    out
}

fn instance_matrices(instance: &Instance) -> Option<Vec<Matrix>> {
    let sources = match &instance.motion {
        Some(motion) if !motion.transforms.is_empty() => &motion.transforms[..],
        _ => std::slice::from_ref(&instance.transform),
    };
    let mut out = Vec::with_capacity(sources.len());
    for source in sources {
        out.push(matrix(*source)?);
    }
    Some(out)
}

fn grow(target: &mut Option<Bounds>, value: Bounds) {
    match target.as_mut() {
        Some(current) => current.union(value),
        None => *target = Some(value),
    }
}

fn bounds_from_min_max(min: [f32; 3], max: [f32; 3]) -> Option<Bounds> {
    let min = min.map(f64::from);
    let max = max.map(f64::from);
    for axis in 0..3 {
        if !min[axis].is_finite() || !max[axis].is_finite() || min[axis] > max[axis] {
            return None;
        }
    }
    Some(Bounds { min, max })
}

fn sphere_bounds(center: [f32; 3], radius: f32) -> Option<Bounds> {
    let center = center.map(f64::from);
    let radius = f64::from(radius);
    if !center.iter().all(|value| value.is_finite()) || !radius.is_finite() || radius < 0.0 {
        return None;
    }
    Some(Bounds {
        min: [center[0] - radius, center[1] - radius, center[2] - radius],
        max: [center[0] + radius, center[1] + radius, center[2] + radius],
    })
}

fn geometry_bounds(geometry: &Geometry) -> Result<Option<Bounds>, &'static str> {
    let mut out = None;
    match geometry {
        Geometry::Triangles(triangles) => {
            for frame in &triangles.keyframes {
                for triangle in frame {
                    for vertex in triangle.vertices {
                        let point =
                            Bounds::point(vertex.map(f64::from)).ok_or("non-finite-geometry")?;
                        grow(&mut out, point);
                    }
                }
            }
        }
        Geometry::DenseGeometryFormatTriangles(triangles) => {
            for frame in &triangles.keyframes {
                for triangle in frame {
                    for vertex in triangle.vertices {
                        let point =
                            Bounds::point(vertex.map(f64::from)).ok_or("non-finite-geometry")?;
                        grow(&mut out, point);
                    }
                }
            }
        }
        Geometry::Aabbs(aabbs) => {
            for frame in &aabbs.keyframes {
                for bounds in frame {
                    let bounds =
                        bounds_from_min_max(bounds.min, bounds.max).ok_or("invalid-bounds")?;
                    grow(&mut out, bounds);
                }
            }
        }
        Geometry::Spheres(spheres) => {
            for frame in &spheres.keyframes {
                for sphere in frame {
                    let bounds =
                        sphere_bounds(sphere.center, sphere.radius).ok_or("invalid-bounds")?;
                    grow(&mut out, bounds);
                }
            }
        }
        Geometry::LinearSweptSpheres(spheres) => {
            for frame in &spheres.keyframes {
                for sphere in frame {
                    for endpoint in 0..2 {
                        let bounds =
                            sphere_bounds(sphere.vertices[endpoint], sphere.radii[endpoint])
                                .ok_or("invalid-bounds")?;
                        grow(&mut out, bounds);
                    }
                }
            }
        }
        Geometry::Unsupported { .. } => return Err("undecoded-geometry"),
    }
    Ok(out)
}

fn local_bounds(structure: &Structure) -> Result<Bounds, &'static str> {
    let mut out = None;
    for geometry in &structure.geometries {
        if let Some(bounds) = geometry_bounds(geometry)? {
            grow(&mut out, bounds);
        }
    }
    out.ok_or("empty-geometry")
}

fn structure_bounds(
    scene: &Scene,
    key: StructureKey,
    transforms: &[Matrix],
    depth: u32,
) -> Result<Bounds, &'static str> {
    if depth > 8 {
        return Err("reference-depth");
    }
    let structure = scene.structure(key).ok_or("missing-structure")?;
    if structure.restored {
        return Err("restored-content");
    }
    match structure.kind {
        StructureKind::TopLevel | StructureKind::OpacityMicromap => Err("invalid-reference-kind"),
        StructureKind::BottomLevel
        | StructureKind::Cluster
        | StructureKind::ClusterTemplate
        | StructureKind::ClusterBottomLevel => {
            let local = local_bounds(structure)?;
            let mut out = None;
            for &transform in transforms {
                let transformed =
                    transform_bounds(local, transform).ok_or("non-finite-transform")?;
                grow(&mut out, transformed);
            }
            out.ok_or("non-finite-transform")
        }
        StructureKind::MidLevel => {
            let mut out = None;
            for instance in &structure.instances {
                let key = instance.structure.ok_or("unresolved-nested-reference")?;
                let child = instance_matrices(instance).ok_or("non-finite-transform")?;
                let mut combined = Vec::with_capacity(transforms.len() * child.len());
                for &parent in transforms {
                    for &child in &child {
                        combined.push(compose(parent, child));
                    }
                }
                let bounds = structure_bounds(scene, key, &combined, depth + 1)?;
                grow(&mut out, bounds);
            }
            out.ok_or("empty-geometry")
        }
    }
}

pub fn analyze(scene: &Scene, event: Option<u32>, resource: Option<u32>, limit: usize) -> Report {
    let mut latest: BTreeMap<StructureKey, &Structure> = BTreeMap::new();
    for structure in &scene.structures {
        latest.insert(structure.key, structure);
    }
    let selected: Vec<&Structure> = latest
        .values()
        .copied()
        .filter(|structure| structure.kind == StructureKind::TopLevel)
        .filter(|structure| event.is_none_or(|event| structure.event == event))
        .filter(|structure| resource.is_none_or(|resource| structure.key.id.raw() == resource))
        .collect();
    let mut report = Report {
        frame: scene.frame,
        structures: selected.len(),
        instances: 0,
        total_pairs: 0,
        issues: Vec::new(),
        pairs: Vec::new(),
    };
    for tlas in selected {
        let mut bounds: Vec<Option<(StructureKey, Bounds)>> =
            Vec::with_capacity(tlas.instances.len());
        for (instance_index, instance) in tlas.instances.iter().enumerate() {
            report.instances += 1;
            if instance.mask == 0 {
                report.issues.push(Issue {
                    tlas: tlas.key.id.raw(),
                    tlas_offset: tlas.key.offset,
                    instance: instance_index,
                    reason: "mask-zero",
                    reference: instance.reference,
                });
            }
            let Some(matrices) = instance_matrices(instance) else {
                report.issues.push(Issue {
                    tlas: tlas.key.id.raw(),
                    tlas_offset: tlas.key.offset,
                    instance: instance_index,
                    reason: "non-finite-transform",
                    reference: instance.reference,
                });
                bounds.push(None);
                continue;
            };
            let Some(key) = instance.structure else {
                report.issues.push(Issue {
                    tlas: tlas.key.id.raw(),
                    tlas_offset: tlas.key.offset,
                    instance: instance_index,
                    reason: "unresolved-reference",
                    reference: instance.reference,
                });
                bounds.push(None);
                continue;
            };
            match structure_bounds(scene, key, &matrices, 0) {
                Ok(world) => bounds.push(Some((key, world))),
                Err(reason) => {
                    report.issues.push(Issue {
                        tlas: tlas.key.id.raw(),
                        tlas_offset: tlas.key.offset,
                        instance: instance_index,
                        reason,
                        reference: instance.reference,
                    });
                    bounds.push(None);
                }
            }
        }
        for first in 0..bounds.len() {
            let Some((first_key, first_bounds)) = bounds[first] else {
                continue;
            };
            for (second, entry) in bounds.iter().enumerate().skip(first + 1) {
                let Some((second_key, second_bounds)) = *entry else {
                    continue;
                };
                let Some(intersection) = first_bounds.intersects(second_bounds) else {
                    continue;
                };
                report.total_pairs += 1;
                if report.pairs.len() < limit {
                    report.pairs.push(Pair {
                        tlas: tlas.key.id.raw(),
                        tlas_offset: tlas.key.offset,
                        first,
                        second,
                        first_blas: first_key.id.raw(),
                        first_blas_offset: first_key.offset,
                        second_blas: second_key.id.raw(),
                        second_blas_offset: second_key.offset,
                        intersection,
                    });
                }
            }
        }
    }
    report
}

fn number(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        format!("{value}")
    }
}

fn bounds_text(bounds: Bounds) -> String {
    format!(
        "{},{},{}..{},{},{}",
        number(bounds.min[0]),
        number(bounds.min[1]),
        number(bounds.min[2]),
        number(bounds.max[0]),
        number(bounds.max[1]),
        number(bounds.max[2])
    )
}

pub fn text(report: &Report) -> String {
    let mut out = format!(
        "overlap frame={} structures={} instances={} pairs={} shown={}\n",
        report.frame,
        report.structures,
        report.instances,
        report.total_pairs,
        report.pairs.len()
    );
    for issue in &report.issues {
        let _ = writeln!(
            out,
            "issue tlas={}@{} instance={} reason={} reference=0x{:x}",
            issue.tlas, issue.tlas_offset, issue.instance, issue.reason, issue.reference
        );
    }
    for pair in &report.pairs {
        let _ = writeln!(
            out,
            "pair tlas={}@{} first={} second={} blas={}@{},{}@{} intersection={}",
            pair.tlas,
            pair.tlas_offset,
            pair.first,
            pair.second,
            pair.first_blas,
            pair.first_blas_offset,
            pair.second_blas,
            pair.second_blas_offset,
            bounds_text(pair.intersection)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acceleration::{Structure, Triangle, Triangles};
    use godray_core::ObjectId;

    fn triangle_structure(id: u32, min_x: f32, max_x: f32, event: u32) -> Structure {
        Structure {
            event,
            key: StructureKey {
                id: ObjectId::from_raw(id),
                offset: 0,
            },
            kind: StructureKind::BottomLevel,
            flags: 0,
            geometries: vec![Geometry::Triangles(Triangles {
                flags: 0,
                vertices: Vec::new(),
                vertex_format: godray_image::PixelFormat::R32G32B32Sfloat,
                index: None,
                transform: None,
                transform_layout: crate::acceleration::TransformLayout::RowMajor,
                primitive_count: 1,
                primitive_offset: 0,
                first_vertex: 0,
                transform_offset: 0,
                indirect: false,
                omm: None,
                keyframes: vec![vec![Triangle {
                    vertices: [[min_x, 0.0, 0.0], [max_x, 0.0, 0.0], [min_x, 1.0, 0.0]],
                }]],
            })],
            instances: Vec::new(),
            source: None,
            restored: false,
        }
    }

    fn instance(blas: u32, translate_x: f32) -> Instance {
        Instance {
            transform: [
                [1.0, 0.0, 0.0, translate_x],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            custom_index: 0,
            mask: 0xff,
            sbt_offset: 0,
            flags: 0,
            reference: 0x1000 + u64::from(blas),
            structure: Some(StructureKey {
                id: ObjectId::from_raw(blas),
                offset: 0,
            }),
            motion: None,
        }
    }

    fn scene() -> Scene {
        Scene {
            frame: 1,
            structures: vec![
                triangle_structure(10, 0.0, 2.0, 1),
                triangle_structure(11, 0.0, 2.0, 1),
                Structure {
                    event: 2,
                    key: StructureKey {
                        id: ObjectId::from_raw(20),
                        offset: 0,
                    },
                    kind: StructureKind::TopLevel,
                    flags: 0,
                    geometries: Vec::new(),
                    instances: vec![instance(10, 0.0), instance(11, 1.0), instance(11, 10.0)],
                    source: None,
                    restored: false,
                },
            ],
        }
    }

    #[test]
    fn reports_world_bound_overlaps_and_limit() {
        let report = analyze(&scene(), None, None, 1);
        assert_eq!(report.structures, 1);
        assert_eq!(report.instances, 3);
        assert_eq!(report.total_pairs, 1);
        assert_eq!(report.pairs.len(), 1);
        let pair = &report.pairs[0];
        assert_eq!((pair.first, pair.second), (0, 1));
        assert_eq!(pair.intersection.min, [1.0, 0.0, 0.0]);
        assert_eq!(pair.intersection.max, [2.0, 1.0, 0.0]);
        assert!(text(&report).contains("pair tlas=20@0 first=0 second=1"));
    }

    #[test]
    fn reports_nested_mid_level_overlaps() {
        let mut scene = scene();
        scene.structures.push(Structure {
            event: 1,
            key: StructureKey {
                id: ObjectId::from_raw(12),
                offset: 0,
            },
            kind: StructureKind::MidLevel,
            flags: 0,
            geometries: Vec::new(),
            instances: vec![instance(10, 1.0)],
            source: None,
            restored: false,
        });
        scene.structures.push(Structure {
            event: 2,
            key: StructureKey {
                id: ObjectId::from_raw(21),
                offset: 0,
            },
            kind: StructureKind::TopLevel,
            flags: 0,
            geometries: Vec::new(),
            instances: vec![instance(12, 0.0), instance(12, 1.0)],
            source: None,
            restored: false,
        });
        let report = analyze(&scene, Some(2), Some(21), 8);
        assert_eq!(report.structures, 1);
        assert_eq!(report.instances, 2);
        assert_eq!(report.total_pairs, 1);
        let pair = &report.pairs[0];
        assert_eq!((pair.first_blas, pair.second_blas), (12, 12));
        assert_eq!(pair.intersection.min, [2.0, 0.0, 0.0]);
        assert_eq!(pair.intersection.max, [3.0, 1.0, 0.0]);
    }

    #[test]
    fn reports_unresolved_instances() {
        let mut scene = scene();
        let tlas = scene.structures.last_mut().expect("test has a top level");
        tlas.instances[2].structure = None;
        let report = analyze(&scene, Some(2), Some(20), 8);
        assert_eq!(report.total_pairs, 1);
        assert!(report.issues.iter().any(|issue| {
            issue.instance == 2
                && issue.reason == "unresolved-reference"
                && issue.reference == 0x100b
        }));
    }
}
