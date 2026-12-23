use std::collections::{BTreeMap, BTreeSet};

use godray_shader::dxil::meshout::{
    DOMAIN_CURSOR_OFFSET, DOMAIN_INNER_SLOTS, DOMAIN_META_COORD_OFFSET, DOMAIN_META_INNER_OFFSET,
    DOMAIN_META_OUTER_OFFSET, DOMAIN_META_PATCH_OFFSET, DOMAIN_OUTER_SLOTS, OutputMirror,
};
use godray_shader::meshout::LeafKind;
use godray_shader::tcsout::InstrumentedControl;
use godray_shader::tesout::{
    DomainMode, InstrumentedEvaluation, SpacingMode, TessMode, VERTEX_DATA_OFFSET,
    VERTEX_KEY_OFFSET, VERTEX_PATCH_OFFSET, VERTEX_PRESENT_MARK, VERTEX_PRESENT_OFFSET,
};
use thiserror::Error;

use crate::meshgeom::read_scalar;
use crate::tessgen::{
    DomainOrigin, Spacing, TessDomain, TessLevel, TessParameter, VertexOrder, tessellate,
};
use crate::vsgeom::{ExportMesh, Primitive, PrimitiveKind};

#[derive(Debug, Error)]
pub enum Error {
    #[error("tessellation extraction has no vertex output data for patch {patch}")]
    MissingVertices { patch: u32 },
    #[error("tessellation extraction output ended before vertex {vertex} completed")]
    Truncated { vertex: u64 },
    #[error("tessellation mirror overflowed its {capacity}-vertex capacity")]
    MirrorOverflow { capacity: u32 },
    #[error("the tessellation evaluation shader exposes no position output to export")]
    MissingPosition,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct CoordKey {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

pub const COORD_TOLERANCE: f32 = 2.0 / 65536.0;

impl CoordKey {
    pub fn of(x: f32, y: f32, z: f32) -> CoordKey {
        CoordKey {
            x: x.to_bits(),
            y: y.to_bits(),
            z: z.to_bits(),
        }
    }

    pub fn lattice(u: f32, v: f32, barycentric: bool) -> CoordKey {
        if barycentric {
            let w = (1.0 - u - v).max(0.0);
            CoordKey::of(u, v, w)
        } else {
            CoordKey::of(u, v, 0.0)
        }
    }

    pub fn raw(bits: [u32; 3]) -> CoordKey {
        CoordKey {
            x: bits[0],
            y: bits[1],
            z: bits[2],
        }
    }

    pub fn float(&self) -> (f32, f32, f32) {
        (
            f32::from_bits(self.x),
            f32::from_bits(self.y),
            f32::from_bits(self.z),
        )
    }

    pub fn distance(&self, other: &CoordKey) -> f32 {
        let (ax, ay, az) = self.float();
        let (bx, by, bz) = other.float();
        (ax - bx).abs() + (ay - by).abs() + (az - bz).abs()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ControlLevels {
    pub outer: [f32; 4],
    pub inner: [f32; 2],
}

fn leaf_index_of(leaf: &godray_shader::meshout::OutputLeaf) -> u32 {
    *leaf.path.last().unwrap_or(&0)
}

pub fn read_control_levels(
    control: &InstrumentedControl,
    bytes: &[u8],
    patch: u32,
) -> Option<ControlLevels> {
    use godray_shader::interface::MeshBuiltIn;
    let stride = control.stride as usize;
    let slot_index = patch as usize * control.output_vertices.max(1) as usize;
    let base = slot_index.checked_mul(stride)?;
    let mut outer = [0.0f32; 4];
    let mut inner = [0.0f32; 2];
    let mut outer_seen = 0u32;
    for slot in &control.slot {
        for leaf in &slot.leaf {
            let Some(built_in) = leaf.member_built_in.or(slot.built_in) else {
                continue;
            };
            let offset = base + slot.offset as usize + leaf.offset as usize;
            let scalar = match leaf.kind {
                LeafKind::Scalar(scalar) | LeafKind::Vector { scalar, .. } => scalar,
            };
            let value = read_scalar(bytes, offset, scalar) as f32;
            match built_in {
                MeshBuiltIn::Other(12) => {
                    let index = leaf_index_of(leaf).min(1) as usize;
                    inner[index] = value;
                }
                MeshBuiltIn::Other(11) => {
                    let index = leaf_index_of(leaf).min(3) as usize;
                    outer[index] = value;
                    outer_seen += 1;
                }
                _ => {}
            }
        }
    }
    if outer_seen == 0 {
        return None;
    }
    Some(ControlLevels { outer, inner })
}

impl Default for ControlLevels {
    fn default() -> Self {
        ControlLevels {
            outer: [1.0; 4],
            inner: [1.0; 2],
        }
    }
}

#[derive(Clone, Debug)]
pub struct TessGeometry {
    pub columns: Vec<crate::vsgeom::VertexColumn>,
    pub vertices: Vec<Vec<Vec<f64>>>,
    pub vertex_key: Vec<CoordKey>,
    pub vertex_patch: Vec<u32>,
    pub primitives: Vec<Primitive>,
    pub patches: u32,
    pub matched: u32,
    pub orphans: u32,
}

pub struct TessDecodeInput<'a> {
    pub output: &'a InstrumentedEvaluation,
    pub control: &'a InstrumentedControl,
    pub control_bytes: &'a [u8],
    pub bytes: &'a [u8],
    pub vertex_base: u64,
    pub patches: u32,
    pub instance: u32,
    pub instances: u32,
    pub mode: TessMode,
}

fn record_u32(record: &[u8], offset: u32) -> u32 {
    let start = offset as usize;
    if start + 4 > record.len() {
        return 0;
    }
    u32::from_le_bytes(record[start..start + 4].try_into().expect("four bytes"))
}

fn assign_pair(
    used: &mut [bool],
    result: &mut [Option<usize>],
    lattice_index: usize,
    gpu_index: usize,
    gpu: &[(CoordKey, usize)],
) -> bool {
    if used[gpu_index] || result[lattice_index].is_some() {
        return false;
    }
    used[gpu_index] = true;
    result[lattice_index] = Some(gpu[gpu_index].1);
    true
}

fn pair_edge<F: Fn(f32, f32) -> Option<f32>>(
    lattice: &[[f32; 2]],
    gpu: &[(CoordKey, usize)],
    used: &mut [bool],
    result: &mut [Option<usize>],
    parameter: F,
) -> bool {
    let mut left: Vec<(f32, usize)> = lattice
        .iter()
        .enumerate()
        .filter_map(|(index, point)| parameter(point[0], point[1]).map(|key| (key, index)))
        .collect();
    let mut right: Vec<(f32, usize)> = gpu
        .iter()
        .enumerate()
        .filter_map(|(index, (key, _))| {
            let (u, v, _) = key.float();
            parameter(u, v).map(|parameter| (parameter, index))
        })
        .collect();
    if left.len() != right.len() {
        return false;
    }
    left.sort_by(|a, b| a.0.total_cmp(&b.0));
    right.sort_by(|a, b| a.0.total_cmp(&b.0));
    left.iter()
        .zip(right.iter())
        .all(|((_, lattice_index), (_, gpu_index))| {
            assign_pair(used, result, *lattice_index, *gpu_index, gpu)
        })
}

fn pair_interior(
    lattice: &[[f32; 2]],
    gpu: &[(CoordKey, usize)],
    used: &mut [bool],
    result: &mut [Option<usize>],
) -> bool {
    let mut left: Vec<(f32, f32, usize)> = lattice
        .iter()
        .enumerate()
        .filter(|(_, point)| point[0] > 0.0 && point[0] < 1.0 && point[1] > 0.0 && point[1] < 1.0)
        .map(|(index, point)| (point[1], point[0], index))
        .collect();
    let mut right: Vec<(f32, f32, usize)> = gpu
        .iter()
        .enumerate()
        .filter_map(|(index, (key, _))| {
            let (u, v, _) = key.float();
            (u > 0.0 && u < 1.0 && v > 0.0 && v < 1.0).then_some((v, u, index))
        })
        .collect();
    if left.len() != right.len() {
        return false;
    }
    let order = |a: &(f32, f32, usize), b: &(f32, f32, usize)| {
        a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
    };
    left.sort_by(order);
    right.sort_by(order);
    left.iter()
        .zip(right.iter())
        .all(|((_, _, lattice_index), (_, _, gpu_index))| {
            assign_pair(used, result, *lattice_index, *gpu_index, gpu)
        })
}

fn pair_sorted(
    lattice: &[[f32; 2]],
    gpu: &[(CoordKey, usize)],
    barycentric: bool,
    used: &mut [bool],
    result: &mut [Option<usize>],
) -> bool {
    let mut left: Vec<((f32, f32, f32), usize)> = lattice
        .iter()
        .enumerate()
        .map(|(index, point)| {
            (
                CoordKey::lattice(point[0], point[1], barycentric).float(),
                index,
            )
        })
        .collect();
    let mut right: Vec<((f32, f32, f32), usize)> = gpu
        .iter()
        .enumerate()
        .map(|(index, (key, _))| (key.float(), index))
        .collect();
    if left.len() != right.len() {
        return false;
    }
    let order = |a: &((f32, f32, f32), usize), b: &((f32, f32, f32), usize)| {
        a.0.1
            .total_cmp(&b.0.1)
            .then_with(|| a.0.0.total_cmp(&b.0.0))
            .then_with(|| a.0.2.total_cmp(&b.0.2))
    };
    left.sort_by(order);
    right.sort_by(order);
    left.iter()
        .zip(right.iter())
        .all(|((_, lattice_index), (_, gpu_index))| {
            assign_pair(used, result, *lattice_index, *gpu_index, gpu)
        })
}

fn structural_pairs(
    lattice: &[[f32; 2]],
    gpu: &[(CoordKey, usize)],
    barycentric: bool,
    quad: bool,
) -> Option<Vec<Option<usize>>> {
    if lattice.len() != gpu.len() || lattice.is_empty() {
        return None;
    }
    let mut used = vec![false; gpu.len()];
    let mut result = vec![None; lattice.len()];
    if quad {
        for (cx, cy) in [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let lattice_index = lattice
                .iter()
                .position(|point| point[0] == cx && point[1] == cy)?;
            let gpu_index = gpu.iter().position(|(key, _)| {
                let (u, v, _) = key.float();
                u == cx && v == cy
            })?;
            if !assign_pair(&mut used, &mut result, lattice_index, gpu_index, gpu) {
                return None;
            }
        }
        let edges: [fn(f32, f32) -> Option<f32>; 4] = [
            |u, v| (u == 0.0 && v > 0.0 && v < 1.0).then_some(v),
            |u, v| (u == 1.0 && v > 0.0 && v < 1.0).then_some(v),
            |u, v| (v == 0.0 && u > 0.0 && u < 1.0).then_some(u),
            |u, v| (v == 1.0 && u > 0.0 && u < 1.0).then_some(u),
        ];
        for edge in edges {
            if !pair_edge(lattice, gpu, &mut used, &mut result, edge) {
                return None;
            }
        }
        if !pair_interior(lattice, gpu, &mut used, &mut result) {
            return None;
        }
        if result.iter().any(|entry| entry.is_none()) {
            return None;
        }
        return Some(result);
    }
    pair_sorted(lattice, gpu, barycentric, &mut used, &mut result)
        .then_some(result)
        .filter(|result| result.iter().all(|entry| entry.is_some()))
}

pub fn decode_tessellation(input: &TessDecodeInput) -> Result<TessGeometry, Error> {
    let record_bytes = input.output.record_bytes as usize;
    let base = input.vertex_base as usize;
    let patch_stride = patch_vertex_stride(input.patches, input.output, input.bytes, base);
    let mut gpu_rows: Vec<(u32, CoordKey, Vec<Vec<f64>>)> = Vec::new();
    let region_capacity = patch_stride / record_bytes.max(1);
    for patch in 0..input.patches {
        let patch_base = base + patch as usize * patch_stride;
        for ordinal in 0..region_capacity.min(4096) {
            let record = patch_base + ordinal * record_bytes;
            if record + record_bytes > input.bytes.len() {
                break;
            }
            let slice = &input.bytes[record..record + record_bytes];
            if record_u32(slice, VERTEX_PRESENT_OFFSET) != VERTEX_PRESENT_MARK {
                continue;
            }
            let key = [
                record_u32(slice, VERTEX_KEY_OFFSET),
                record_u32(slice, VERTEX_KEY_OFFSET + 4),
                record_u32(slice, VERTEX_KEY_OFFSET + 8),
            ];
            let patch_tag = record_u32(slice, VERTEX_PATCH_OFFSET);
            let owner = patch_tag.min(input.patches.saturating_sub(1));
            let mut row: Vec<Vec<f64>> = Vec::new();
            for slot in &input.output.slot {
                let mut components = Vec::new();
                for leaf in &slot.leaf {
                    let leaf_base =
                        VERTEX_DATA_OFFSET as usize + slot.offset as usize + leaf.offset as usize;
                    match leaf.kind {
                        LeafKind::Scalar(scalar) => {
                            components.push(read_scalar(slice, leaf_base, scalar));
                        }
                        LeafKind::Vector { scalar, count } => {
                            for component in 0..count {
                                components.push(read_scalar(
                                    slice,
                                    leaf_base + component as usize * scalar.size() as usize,
                                    scalar,
                                ));
                            }
                        }
                    }
                }
                row.push(components);
            }
            gpu_rows.push((owner, CoordKey::raw(key), row));
        }
    }
    let columns = crate::vsgeom::columns_of(&godray_shader::vsout::VertexOutput {
        stride: input.output.stride,
        slot: input.output.slot.clone(),
        spec_id: input.output.spec_id,
    });
    assemble_tessellation(
        input.mode,
        input.patches,
        |patch| read_control_levels(input.control, input.control_bytes, patch).unwrap_or_default(),
        gpu_rows,
        columns,
    )
}

pub fn assemble_tessellation(
    mode: TessMode,
    patches: u32,
    control_levels: impl Fn(u32) -> ControlLevels,
    gpu_rows: Vec<(u32, CoordKey, Vec<Vec<f64>>)>,
    columns: Vec<crate::vsgeom::VertexColumn>,
) -> Result<TessGeometry, Error> {
    let domain = match mode.domain {
        DomainMode::Triangle => TessDomain::Triangle,
        DomainMode::Quad => TessDomain::Quad,
        DomainMode::Isoline => TessDomain::Isoline,
    };
    let spacing = match mode.spacing {
        SpacingMode::Equal => Spacing::Equal,
        SpacingMode::FractionalEven => Spacing::FractionalEven,
        SpacingMode::FractionalOdd => Spacing::FractionalOdd,
    };
    let order = match mode.clockwise {
        true => VertexOrder::Clockwise,
        false => VertexOrder::CounterClockwise,
    };
    let barycentric = matches!(domain, TessDomain::Triangle);
    let mut patch_gpu: BTreeMap<u32, BTreeMap<CoordKey, usize>> = BTreeMap::new();
    for (row_index, (owner, key, _)) in gpu_rows.iter().enumerate() {
        patch_gpu
            .entry(*owner)
            .or_default()
            .entry(*key)
            .or_insert(row_index);
    }
    let mut vertices = Vec::new();
    let mut vertex_key = Vec::new();
    let mut vertex_patch = Vec::new();
    let mut primitives = Vec::new();
    let mut matched = 0u32;
    let mut orphans = 0u32;
    for ordinal in 0..patches {
        let levels = control_levels(ordinal);
        if levels.outer[..3]
            .iter()
            .any(|level| *level <= 0.0 || level.is_nan())
        {
            continue;
        }
        let parameter = TessParameter {
            domain,
            spacing,
            order,
            origin: DomainOrigin::LowerLeft,
            point_mode: mode.point,
            level: TessLevel {
                outer: levels.outer,
                inner: levels.inner,
            },
            max_level: 64.0,
        };
        let mesh = tessellate(&parameter);
        let empty = BTreeMap::new();
        let gpu_map = patch_gpu.get(&ordinal).unwrap_or(&empty);
        let gpu_entries: Vec<(CoordKey, usize)> =
            gpu_map.iter().map(|(key, row)| (*key, *row)).collect();
        let mut mapping: Vec<Option<usize>> = vec![None; mesh.vertex.len()];
        let mut used_rows: BTreeSet<usize> = BTreeSet::new();
        let mut exact_matches = 0usize;
        for (lattice_index, point) in mesh.vertex.iter().enumerate() {
            let key = CoordKey::lattice(point[0], point[1], barycentric);
            let hit = gpu_map.get(&key).copied().or_else(|| {
                gpu_entries
                    .iter()
                    .map(|(other, row)| (other.distance(&key), *row))
                    .filter(|(distance, _)| *distance <= COORD_TOLERANCE)
                    .min_by(|(a, _), (b, _)| a.total_cmp(b))
                    .map(|(_, row)| row)
            });
            if let Some(row) = hit
                && used_rows.insert(row)
            {
                mapping[lattice_index] = Some(row);
                exact_matches += 1;
            }
        }
        if exact_matches < mesh.vertex.len()
            && let Some(paired) = structural_pairs(
                &mesh.vertex,
                &gpu_entries,
                barycentric,
                matches!(domain, TessDomain::Quad),
            )
        {
            mapping = paired;
        }
        let mut remap: Vec<u32> = vec![u32::MAX; mesh.vertex.len()];
        for (lattice_index, hit) in mapping.iter().enumerate() {
            if let Some(gpu_index) = hit {
                let (_, gpu_key, row) = &gpu_rows[*gpu_index];
                let global = vertices.len() as u32;
                vertices.push(row.clone());
                vertex_key.push(*gpu_key);
                vertex_patch.push(ordinal);
                remap[lattice_index] = global;
                matched += 1;
            } else {
                orphans += 1;
            }
        }
        let mut emit = |corners: &[u32], kind: PrimitiveKind| {
            let mut valid = true;
            let mapped: Vec<u32> = corners
                .iter()
                .map(|index| {
                    let mapped = remap[*index as usize];
                    if mapped == u32::MAX {
                        valid = false;
                    }
                    mapped
                })
                .collect();
            if valid {
                primitives.push(Primitive {
                    kind,
                    vertex: mapped,
                });
            }
        };
        for corners in &mesh.triangle {
            emit(corners, PrimitiveKind::Triangle);
        }
        for corners in &mesh.line {
            emit(corners, PrimitiveKind::Line);
        }
        for index in &mesh.point {
            emit(&[*index], PrimitiveKind::Point);
        }
    }
    Ok(TessGeometry {
        columns,
        vertices,
        vertex_key,
        vertex_patch,
        primitives,
        patches,
        matched,
        orphans,
    })
}

fn patch_vertex_stride(
    patches: u32,
    output: &InstrumentedEvaluation,
    bytes: &[u8],
    base: usize,
) -> usize {
    if patches < 2 || base == 0 || bytes.len() < base + 16 {
        return output.record_bytes as usize * 4096;
    }
    let span = bytes.len().saturating_sub(base);
    let uniform = span / patches.max(1) as usize;
    uniform.max(output.record_bytes as usize)
}

pub fn decode_domain_mirror(
    mirror: &OutputMirror,
    bytes: &[u8],
    mode: TessMode,
    patches: u32,
    data_offset: u32,
    meta_offset: u32,
    meta_stride: u32,
    capacity: u32,
) -> Result<TessGeometry, Error> {
    let header = record_u32(bytes, DOMAIN_CURSOR_OFFSET);
    let overflow = record_u32(bytes, DOMAIN_CURSOR_OFFSET + 4);
    if overflow != 0 || header > capacity {
        return Err(Error::MirrorOverflow { capacity });
    }
    let data_end =
        u64::from(data_offset).saturating_add(u64::from(capacity) * u64::from(mirror.stride));
    let meta_end =
        u64::from(meta_offset).saturating_add(u64::from(capacity) * u64::from(meta_stride));
    if data_end > bytes.len() as u64 || meta_end > bytes.len() as u64 {
        return Err(Error::Truncated {
            vertex: u64::from(capacity),
        });
    }
    let output = crate::dxmesh::vertex_output(mirror);
    let data = &bytes[data_offset as usize..];
    let mut levels: BTreeMap<u32, ControlLevels> = BTreeMap::new();
    let mut gpu_rows: Vec<(u32, CoordKey, Vec<Vec<f64>>)> = Vec::new();
    for record in 0..header {
        let base = meta_offset as usize + record as usize * meta_stride as usize;
        let read_word = |offset: u32| -> u32 {
            let start = base + offset as usize;
            bytes
                .get(start..start + 4)
                .map(|slice| u32::from_le_bytes(slice.try_into().expect("four bytes")))
                .unwrap_or(0)
        };
        let read = |offset: u32| -> f32 { f32::from_bits(read_word(offset)) };
        let patch = read_word(DOMAIN_META_PATCH_OFFSET);
        let key = [
            read_word(DOMAIN_META_COORD_OFFSET),
            read_word(DOMAIN_META_COORD_OFFSET + 4),
            read_word(DOMAIN_META_COORD_OFFSET + 8),
        ];
        let mut control = ControlLevels {
            outer: [0.0; 4],
            inner: [0.0; 2],
        };
        for slot in 0..DOMAIN_OUTER_SLOTS {
            control.outer[slot as usize] = read(DOMAIN_META_OUTER_OFFSET + slot * 4);
        }
        for slot in 0..DOMAIN_INNER_SLOTS {
            control.inner[slot as usize] = read(DOMAIN_META_INNER_OFFSET + slot * 4);
        }
        levels.entry(patch).or_insert(control);
        let row =
            crate::vsgeom::read_vertex_slot(&output, data, u64::from(record)).map_err(|_| {
                Error::Truncated {
                    vertex: u64::from(record),
                }
            })?;
        gpu_rows.push((
            patch.min(patches.saturating_sub(1)),
            CoordKey::raw(key),
            row,
        ));
    }
    let columns = crate::vsgeom::columns_of(&output);
    let levels = &levels;
    assemble_tessellation(
        mode,
        patches,
        |patch| levels.get(&patch).copied().unwrap_or_default(),
        gpu_rows,
        columns,
    )
}

pub fn export_mesh(
    geometry: &TessGeometry,
    output: &InstrumentedEvaluation,
) -> Result<ExportMesh, Error> {
    export_mesh_geometry(geometry, output.stride, &output.slot)
}

pub fn export_mesh_geometry(
    geometry: &TessGeometry,
    stride: u32,
    slots: &[godray_shader::vsout::VertexSlot],
) -> Result<ExportMesh, Error> {
    export_mesh_rows(
        stride,
        slots,
        &geometry.vertices,
        geometry.primitives.clone(),
    )
}

pub fn export_mesh_rows(
    stride: u32,
    slots: &[godray_shader::vsout::VertexSlot],
    rows: &[Vec<Vec<f64>>],
    primitive: Vec<Primitive>,
) -> Result<ExportMesh, Error> {
    let vertex_output = godray_shader::vsout::VertexOutput {
        stride,
        slot: slots.to_vec(),
        spec_id: 0,
    };
    let position_index = crate::vsgeom::position_column(&vertex_output)
        .or_else(|| {
            slots.iter().position(|slot| {
                slot.leaf.first().is_some_and(|leaf| {
                    matches!(
                        leaf.kind,
                        LeafKind::Vector { count, .. } if count >= 3
                    )
                })
            })
        })
        .ok_or(Error::MissingPosition)?;
    let normal_index = slots
        .iter()
        .position(|slot| slot.name.to_lowercase().contains("normal"));
    let uv_index = slots.iter().position(|slot| {
        let name = slot.name.to_lowercase();
        name.contains("texcoord") || name.contains("uv")
    });
    let mut position = Vec::new();
    let mut normal = Vec::new();
    let mut uv = Vec::new();
    for row in rows {
        let channel = |column: usize, component: usize| -> f64 {
            row.get(column)
                .and_then(|leaf| leaf.get(component))
                .copied()
                .unwrap_or(0.0)
        };
        position.push([
            channel(position_index, 0),
            channel(position_index, 1),
            channel(position_index, 2),
        ]);
        if let Some(column) = normal_index {
            normal.push([channel(column, 0), channel(column, 1), channel(column, 2)]);
        }
        if let Some(column) = uv_index {
            uv.push([channel(column, 0), channel(column, 1)]);
        }
    }
    if normal.len() != position.len() {
        normal.clear();
    }
    if uv.len() != position.len() {
        uv.clear();
    }
    Ok(ExportMesh {
        position,
        normal,
        uv,
        primitive,
    })
}

fn record_rows(values: &[[f64; 4]]) -> Vec<Vec<f64>> {
    values.iter().map(|value| value.to_vec()).collect()
}

fn tess_coord_2d(tesscoord: [f32; 3], components: u32) -> [f64; 2] {
    let u = f64::from(tesscoord[0]);
    let v = f64::from(tesscoord[1]);
    if components == 3 {
        let w = f64::from(tesscoord[2]);
        [v + 0.5 * w, w * 0.866_025_403_784_438_6]
    } else {
        [u, v]
    }
}

fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn in_circle(a: [f64; 2], b: [f64; 2], c: [f64; 2], p: [f64; 2]) -> f64 {
    let ax = a[0] - p[0];
    let ay = a[1] - p[1];
    let bx = b[0] - p[0];
    let by = b[1] - p[1];
    let cx = c[0] - p[0];
    let cy = c[1] - p[1];
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    ax * (by * c2 - b2 * cy) - ay * (bx * c2 - b2 * cx) + a2 * (bx * cy - by * cx)
}

fn oriented_triangle(points: &[[f64; 2]], a: usize, b: usize, c: usize) -> Option<[usize; 3]> {
    let area = cross(points[a], points[b], points[c]);
    if area > 1e-14 {
        Some([a, b, c])
    } else if area < -1e-14 {
        Some([a, c, b])
    } else {
        None
    }
}

fn delaunay(points: &[[f64; 2]]) -> Vec<[usize; 3]> {
    if points.len() < 3 {
        return Vec::new();
    }
    let min_x = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let max_x = points
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let max_y = points
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max);
    let center = [(min_x + max_x) * 0.5, (min_y + max_y) * 0.5];
    let span = (max_x - min_x).max(max_y - min_y).max(1e-6);
    let mut all = points.to_vec();
    let base = all.len();
    all.push([center[0] - 20.0 * span, center[1] - 10.0 * span]);
    all.push([center[0] + 20.0 * span, center[1] - 10.0 * span]);
    all.push([center[0], center[1] + 20.0 * span]);
    let mut triangles = vec![[base, base + 1, base + 2]];
    for index in 0..points.len() {
        let point = all[index];
        let mut bad = vec![false; triangles.len()];
        let mut edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for (slot, triangle) in triangles.iter().enumerate() {
            if in_circle(all[triangle[0]], all[triangle[1]], all[triangle[2]], point) > 0.0 {
                bad[slot] = true;
                for (a, b) in [
                    (triangle[0], triangle[1]),
                    (triangle[1], triangle[2]),
                    (triangle[2], triangle[0]),
                ] {
                    let key = (a.min(b), a.max(b));
                    *edges.entry(key).or_insert(0) += 1;
                }
            }
        }
        let boundary: Vec<(usize, usize)> = edges
            .into_iter()
            .filter_map(|(edge, count)| (count == 1).then_some(edge))
            .collect();
        let mut next = Vec::with_capacity(triangles.len() + boundary.len());
        for (slot, triangle) in triangles.into_iter().enumerate() {
            if !bad[slot] {
                next.push(triangle);
            }
        }
        for (a, b) in boundary {
            if let Some(triangle) = oriented_triangle(&all, a, b, index) {
                next.push(triangle);
            }
        }
        triangles = next;
    }
    let mut result: Vec<[usize; 3]> = triangles
        .into_iter()
        .filter(|triangle| triangle.iter().all(|vertex| *vertex < base))
        .filter(|triangle| {
            cross(
                points[triangle[0]],
                points[triangle[1]],
                points[triangle[2]],
            )
            .abs()
                > 1e-14
        })
        .collect();
    result.sort_unstable();
    result.dedup();
    result
}

pub fn metal_post_tess_mesh(
    output: &godray_shader::msltess::TessOutput,
    records: &[godray_shader::msltess::TessRecord],
) -> Result<ExportMesh, Error> {
    let mut ordered: Vec<&godray_shader::msltess::TessRecord> = records.iter().collect();
    ordered.sort_by(|left, right| {
        left.patch
            .cmp(&right.patch)
            .then_with(|| left.instance.cmp(&right.instance))
            .then_with(|| left.tesscoord[1].total_cmp(&right.tesscoord[1]))
            .then_with(|| left.tesscoord[0].total_cmp(&right.tesscoord[0]))
            .then_with(|| left.tesscoord[2].total_cmp(&right.tesscoord[2]))
            .then_with(|| left.ordinal.cmp(&right.ordinal))
    });
    let mut rows = Vec::new();
    let mut primitive = Vec::new();
    let mut start = 0usize;
    while start < ordered.len() {
        let patch = ordered[start].patch;
        let instance = ordered[start].instance;
        let mut end = start + 1;
        while end < ordered.len()
            && ordered[end].patch == patch
            && ordered[end].instance == instance
        {
            end += 1;
        }
        let group = &ordered[start..end];
        let base = rows.len() as u32;
        for record in group {
            rows.push(record_rows(&record.values));
        }
        let mut seen: BTreeMap<[u32; 3], usize> = BTreeMap::new();
        let mut points = Vec::new();
        let mut row_map = Vec::new();
        for (local, record) in group.iter().enumerate() {
            let key = [
                record.tesscoord[0].to_bits(),
                record.tesscoord[1].to_bits(),
                record.tesscoord[2].to_bits(),
            ];
            if seen.contains_key(&key) {
                continue;
            }
            seen.insert(key, points.len());
            points.push(tess_coord_2d(record.tesscoord, output.tesscoord_components));
            row_map.push(local as u32);
        }
        let triangles = delaunay(&points);
        if triangles.is_empty() {
            for local in 0..group.len() as u32 {
                primitive.push(Primitive {
                    kind: PrimitiveKind::Point,
                    vertex: vec![base + local],
                });
            }
        } else {
            for [a, b, c] in triangles {
                primitive.push(Primitive {
                    kind: PrimitiveKind::Triangle,
                    vertex: vec![base + row_map[a], base + row_map[b], base + row_map[c]],
                });
            }
        }
        start = end;
    }
    export_mesh_rows(output.stride, &output.slot, &rows, primitive)
}

pub fn metal_cage_mesh(
    output: &godray_shader::msltess::TessOutput,
    cage: &godray_shader::msltess::TessCageOutput,
    records: &[godray_shader::msltess::TessCageRecord],
) -> Result<ExportMesh, Error> {
    let mut ordered: Vec<&godray_shader::msltess::TessCageRecord> = records.iter().collect();
    ordered.sort_by_key(|record| record.patch);
    let mut rows = Vec::new();
    let mut primitive = Vec::new();
    let control_points = cage.control_points;
    for record in ordered {
        if record.points.len() != control_points as usize {
            return Err(Error::Truncated {
                vertex: rows.len() as u64,
            });
        }
        let base = rows.len() as u32;
        for point in &record.points {
            rows.push(record_rows(point));
        }
        let edges: &[(u32, u32)] = if output.tesscoord_components == 2 && control_points == 4 {
            &[(0, 1), (1, 3), (3, 2), (2, 0)]
        } else {
            &[]
        };
        if !edges.is_empty() {
            for (left, right) in edges {
                primitive.push(Primitive {
                    kind: PrimitiveKind::Line,
                    vertex: vec![base + left, base + right],
                });
            }
        } else if control_points >= 2 {
            for corner in 0..control_points {
                primitive.push(Primitive {
                    kind: PrimitiveKind::Line,
                    vertex: vec![base + corner, base + (corner + 1) % control_points],
                });
            }
        }
    }
    export_mesh_rows(cage.control_point_stride, &cage.slot, &rows, primitive)
}
