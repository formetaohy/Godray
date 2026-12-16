use std::collections::BTreeMap;

use lampas_shader::meshout::LeafKind;
use lampas_shader::tcsout::InstrumentedControl;
use lampas_shader::tesout::{
    DomainMode, InstrumentedEvaluation, SpacingMode, TessMode, VERTEX_DATA_OFFSET,
    VERTEX_KEY_OFFSET, VERTEX_PATCH_OFFSET,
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
    #[error("the tessellation evaluation shader exposes no position output to export")]
    MissingPosition,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct CoordKey {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl CoordKey {
    pub fn of(x: f32, y: f32, z: f32) -> CoordKey {
        let quantize = |value: f32| -> u32 { (value * 4096.0).round().clamp(0.0, 4096.0) as u32 };
        CoordKey {
            x: quantize(x),
            y: quantize(y),
            z: quantize(z),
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
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ControlLevels {
    pub outer: [f32; 4],
    pub inner: [f32; 2],
}

fn leaf_index_of(leaf: &lampas_shader::meshout::OutputLeaf) -> u32 {
    *leaf.path.last().unwrap_or(&0)
}

pub fn read_control_levels(
    control: &InstrumentedControl,
    bytes: &[u8],
    patch: u32,
) -> Option<ControlLevels> {
    use lampas_shader::interface::MeshBuiltIn;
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
                MeshBuiltIn::Other(29) => {
                    let index = leaf_index_of(leaf).min(1) as usize;
                    inner[index] = value;
                }
                MeshBuiltIn::Other(30) => {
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

pub fn decode_tessellation(input: &TessDecodeInput) -> Result<TessGeometry, Error> {
    let domain = match input.mode.domain {
        DomainMode::Triangle => TessDomain::Triangle,
        DomainMode::Quad => TessDomain::Quad,
        DomainMode::Isoline => TessDomain::Isoline,
    };
    let spacing = match input.mode.spacing {
        SpacingMode::Equal => Spacing::Equal,
        SpacingMode::FractionalEven => Spacing::FractionalEven,
        SpacingMode::FractionalOdd => Spacing::FractionalOdd,
    };
    let order = match input.mode.clockwise {
        true => VertexOrder::Clockwise,
        false => VertexOrder::CounterClockwise,
    };
    let barycentric = matches!(domain, TessDomain::Triangle);
    let record_bytes = input.output.record_bytes as usize;
    let stride = input.output.stride as usize;
    let base = input.vertex_base as usize;
    let patch_stride = patch_vertex_stride(input.patches, input.output, input.bytes, base);
    let mut gpu_vertices: BTreeMap<(u32, CoordKey), usize> = BTreeMap::new();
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
            let key = [
                record_u32(slice, VERTEX_KEY_OFFSET),
                record_u32(slice, VERTEX_KEY_OFFSET + 4),
                record_u32(slice, VERTEX_KEY_OFFSET + 8),
            ];
            if key == [0, 0, 0] {
                continue;
            }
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
            let _ = stride;
            let coord_key = CoordKey::raw(key);
            gpu_rows.push((owner, coord_key, row));
            gpu_vertices.insert((owner, coord_key), gpu_rows.len() - 1);
        }
    }
    let mut vertices = Vec::new();
    let mut vertex_key = Vec::new();
    let mut vertex_patch = Vec::new();
    let mut primitives = Vec::new();
    let mut matched = 0u32;
    let mut orphans = 0u32;
    for ordinal in 0..input.patches {
        let levels =
            read_control_levels(input.control, input.control_bytes, ordinal).unwrap_or_default();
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
            point_mode: input.mode.point,
            level: TessLevel {
                outer: levels.outer,
                inner: levels.inner,
            },
            max_level: 64.0,
        };
        let mesh = tessellate(&parameter);
        let mut local: BTreeMap<CoordKey, u32> = BTreeMap::new();
        for (lattice_index, point) in mesh.vertex.iter().enumerate() {
            let key = CoordKey::lattice(point[0], point[1], barycentric);
            local.insert(key, lattice_index as u32);
        }
        let mut remap: Vec<u32> = vec![u32::MAX; mesh.vertex.len()];
        for (lattice_index, point) in mesh.vertex.iter().enumerate() {
            let key = CoordKey::lattice(point[0], point[1], barycentric);
            let hit = gpu_vertices.get(&(ordinal, key)).copied().or_else(|| {
                gpu_vertices
                    .range((ordinal, CoordKey::raw([0, 0, 0]))..)
                    .take_while(|((patch, _), _)| *patch == ordinal)
                    .min_by_key(|((_, other), _)| {
                        let dx = other.x as i64 - key.x as i64;
                        let dy = other.y as i64 - key.y as i64;
                        let dz = other.z as i64 - key.z as i64;
                        dx * dx + dy * dy + dz * dz
                    })
                    .filter(|((_, other), _)| {
                        let dx = (other.x as i64 - key.x as i64).abs();
                        let dy = (other.y as i64 - key.y as i64).abs();
                        let dz = (other.z as i64 - key.z as i64).abs();
                        dx + dy + dz <= 8
                    })
                    .map(|(_, index)| *index)
            });
            if let Some(gpu_index) = hit {
                let (_, _, row) = &gpu_rows[gpu_index];
                let global = vertices.len() as u32;
                vertices.push(row.clone());
                vertex_key.push(key);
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
    let columns = crate::vsgeom::columns_of(&lampas_shader::vsout::VertexOutput {
        stride: input.output.stride,
        slot: input.output.slot.clone(),
        spec_id: input.output.spec_id,
    });
    Ok(TessGeometry {
        columns,
        vertices,
        vertex_key,
        vertex_patch,
        primitives,
        patches: input.patches,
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

pub fn export_mesh(
    geometry: &TessGeometry,
    output: &InstrumentedEvaluation,
) -> Result<ExportMesh, Error> {
    let vertex_output = lampas_shader::vsout::VertexOutput {
        stride: output.stride,
        slot: output.slot.clone(),
        spec_id: output.spec_id,
    };
    let position_index =
        crate::vsgeom::position_column(&vertex_output).ok_or(Error::MissingPosition)?;
    let normal_index = output
        .slot
        .iter()
        .position(|slot| slot.name.to_lowercase().contains("normal"));
    let uv_index = output.slot.iter().position(|slot| {
        let name = slot.name.to_lowercase();
        name.contains("texcoord") || name.contains("uv")
    });
    let mut position = Vec::new();
    let mut normal = Vec::new();
    let mut uv = Vec::new();
    for row in &geometry.vertices {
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
        primitive: geometry.primitives.clone(),
    })
}
