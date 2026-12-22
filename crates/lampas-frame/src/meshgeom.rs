use lampas_shader::interface::{ScalarKind, ScalarType};
use lampas_shader::meshout::{LeafKind, MeshOutput, OutputLeaf, OutputSlot, TaskOutput};
use thiserror::Error;

use crate::capture::Capture;
use crate::frame::{DrawCall, EventKind, Frame};

#[derive(Debug, Error)]
pub enum Error {
    #[error("the frame has no event {0}")]
    MissingEvent(u32),
    #[error("event {event} is a {kind}, not a draw")]
    NotDraw { event: u32, kind: &'static str },
    #[error("event {event} carries no captured draw parameters")]
    MissingDraw { event: u32 },
    #[error("event {0} is not a mesh task draw")]
    NotMesh(u32),
    #[error("event {0} uses VK_NV_mesh_shader, which geometry cannot decode")]
    NvMesh(u32),
    #[error(
        "event {event} issues {count} draw(s); pass --sub with a value below {count} to choose one"
    )]
    SubDrawOutOfRange { event: u32, count: u32 },
    #[error("the mesh extraction output ended before meshlet {meshlet} completed")]
    Truncated { meshlet: u64 },
}

#[derive(Clone, Debug)]
pub struct MeshColumn {
    pub name: String,
    pub location: Option<u32>,
    pub built_in: Option<String>,
    pub components: u8,
}

#[derive(Clone, Debug)]
pub struct MeshVertex {
    pub vertex: u32,
    pub values: Vec<[f64; 4]>,
}

#[derive(Clone, Debug)]
pub struct MeshPrimitive {
    pub primitive: u32,
    pub indices: Vec<u32>,
    pub values: Vec<[f64; 4]>,
    pub culled: bool,
}

#[derive(Clone, Debug)]
pub struct Meshlet {
    pub meshlet: u64,
    pub vertex_count: u32,
    pub primitive_count: u32,
    pub vertices: Vec<MeshVertex>,
    pub primitives: Vec<MeshPrimitive>,
}

#[derive(Clone, Debug)]
pub struct MeshGeometry {
    pub event: u32,
    pub meshlets: Vec<Meshlet>,
    pub vertex_columns: Vec<MeshColumn>,
    pub primitive_columns: Vec<MeshColumn>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshColumnAnalysis {
    pub name: String,
    pub location: Option<u32>,
    pub built_in: Option<String>,
    pub components: u8,
    pub finite: u64,
    pub non_finite: u64,
    pub min: [Option<f64>; 4],
    pub max: [Option<f64>; 4],
    pub mean: [Option<f64>; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshAnalysis {
    pub topology: Option<&'static str>,
    pub meshlets: u64,
    pub vertices: u64,
    pub primitives: u64,
    pub degenerate: u64,
    pub culled: u64,
    pub non_finite_vertices: u64,
    pub columns: Vec<MeshColumnAnalysis>,
}

struct MeshColumnAccumulator {
    finite: u64,
    non_finite: u64,
    minimum: [f64; 4],
    maximum: [f64; 4],
    sum: [f64; 4],
    count: [u64; 4],
}

impl MeshColumnAccumulator {
    fn new() -> Self {
        Self {
            finite: 0,
            non_finite: 0,
            minimum: [f64::INFINITY; 4],
            maximum: [f64::NEG_INFINITY; 4],
            sum: [0.0; 4],
            count: [0; 4],
        }
    }
}

impl MeshGeometry {
    pub fn analysis(&self) -> MeshAnalysis {
        let mut columns: Vec<MeshColumnAccumulator> = self
            .vertex_columns
            .iter()
            .map(|_| MeshColumnAccumulator::new())
            .collect();
        let mut vertices = 0u64;
        let mut non_finite_vertices = 0u64;
        let mut primitives = 0u64;
        let mut degenerate = 0u64;
        let mut culled = 0u64;
        let mut topology = None;
        for meshlet in &self.meshlets {
            for vertex in &meshlet.vertices {
                vertices += 1;
                let mut vertex_non_finite = false;
                for (column_index, column) in self.vertex_columns.iter().enumerate() {
                    let accumulator = &mut columns[column_index];
                    let components = usize::from(column.components).min(4);
                    let values = vertex.values.get(column_index).copied().unwrap_or([0.0; 4]);
                    for component in 0..components {
                        let value = values[component];
                        if value.is_finite() {
                            accumulator.finite += 1;
                            accumulator.count[component] += 1;
                            accumulator.sum[component] += value;
                            accumulator.minimum[component] =
                                accumulator.minimum[component].min(value);
                            accumulator.maximum[component] =
                                accumulator.maximum[component].max(value);
                        } else {
                            accumulator.non_finite += 1;
                            vertex_non_finite = true;
                        }
                    }
                }
                if vertex_non_finite {
                    non_finite_vertices += 1;
                }
            }
            for primitive in &meshlet.primitives {
                primitives += 1;
                if primitive.culled {
                    culled += 1;
                }
                if topology.is_none() {
                    topology = match primitive.indices.len() {
                        1 => Some("point-list"),
                        2 => Some("line-list"),
                        3 => Some("triangle-list"),
                        _ => None,
                    };
                }
                if primitive.indices.len() >= 3 {
                    let first = primitive.indices[0];
                    if primitive.indices[1..3].contains(&first)
                        || primitive.indices[1] == primitive.indices[2]
                    {
                        degenerate += 1;
                    }
                }
            }
        }
        let columns = self
            .vertex_columns
            .iter()
            .zip(columns)
            .map(|(column, accumulator)| MeshColumnAnalysis {
                name: column.name.clone(),
                location: column.location,
                built_in: column.built_in.clone(),
                components: column.components,
                finite: accumulator.finite,
                non_finite: accumulator.non_finite,
                min: std::array::from_fn(|component| {
                    (accumulator.count[component] > 0).then_some(accumulator.minimum[component])
                }),
                max: std::array::from_fn(|component| {
                    (accumulator.count[component] > 0).then_some(accumulator.maximum[component])
                }),
                mean: std::array::from_fn(|component| {
                    (accumulator.count[component] > 0)
                        .then(|| accumulator.sum[component] / accumulator.count[component] as f64)
                }),
            })
            .collect();
        MeshAnalysis {
            topology,
            meshlets: self.meshlets.len() as u64,
            vertices,
            primitives,
            degenerate,
            culled,
            non_finite_vertices,
            columns,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum MeshShape {
    Direct { groups: [u32; 3] },
    Indirect,
    IndirectCount,
}

impl MeshShape {
    pub fn of(capture: &Capture, frame: &Frame, event: u32) -> Result<Self, Error> {
        let entry = frame
            .events
            .iter()
            .find(|candidate| candidate.id.raw() == event)
            .ok_or(Error::MissingEvent(event))?;
        if entry.kind != EventKind::Draw {
            return Err(Error::NotDraw {
                event,
                kind: entry.kind.name(),
            });
        }
        let call = entry.draw.clone().ok_or(Error::MissingDraw { event })?;
        let _ = capture;
        match call {
            DrawCall::MeshTasks { group_count } => Ok(MeshShape::Direct {
                groups: group_count,
            }),
            DrawCall::MeshTasksNv { .. } => Err(Error::NvMesh(event)),
            DrawCall::MeshTasksIndirect { .. } => Ok(MeshShape::Indirect),
            DrawCall::MeshTasksIndirectCount { .. } => Ok(MeshShape::IndirectCount),
            _ => Err(Error::NotMesh(event)),
        }
    }
}

pub fn decode_mesh(
    output: &MeshOutput,
    bytes: &[u8],
    meshlets: u64,
) -> Result<MeshGeometry, Error> {
    let mut decoded = Vec::new();
    for meshlet in 0..meshlets {
        decoded.push(decode_meshlet(output, bytes, meshlet)?);
    }
    let vertex_columns = output.vertex_slot.iter().map(column_of).collect::<Vec<_>>();
    let primitive_columns = output
        .primitive_slot
        .iter()
        .map(column_of)
        .collect::<Vec<_>>();
    Ok(MeshGeometry {
        event: 0,
        meshlets: decoded,
        vertex_columns,
        primitive_columns,
    })
}

fn column_of(slot: &OutputSlot) -> MeshColumn {
    let leaf = slot.leaf.first();
    MeshColumn {
        name: slot.name.clone(),
        location: slot.location,
        built_in: slot
            .built_in
            .or_else(|| leaf.and_then(|leaf| leaf.member_built_in))
            .map(|built_in| format!("{built_in:?}")),
        components: leaf
            .map(|leaf| match leaf.kind {
                LeafKind::Scalar(_) => 1,
                LeafKind::Vector { count, .. } => count.min(4) as u8,
            })
            .unwrap_or(0),
    }
}

fn decode_meshlet(output: &MeshOutput, bytes: &[u8], meshlet: u64) -> Result<Meshlet, Error> {
    let base = output.meshlet_offset(meshlet) as usize;
    let stride = output.meshlet_stride as usize;
    let end = base.saturating_add(stride);
    if end > bytes.len() {
        return Err(Error::Truncated { meshlet });
    }
    let data = &bytes[base..end];
    let counts = read_u32s(data, output.counts_offset as usize, 2);
    let (vertex_count, primitive_count) = (counts[0], counts[1]);
    let mut vertices = Vec::new();
    for vertex in 0..vertex_count.min(output.max_vertices) {
        let mut values = Vec::new();
        for slot in &output.vertex_slot {
            values.push(read_slot(slot, data, vertex));
        }
        vertices.push(MeshVertex { vertex, values });
    }
    let mut primitives = Vec::new();
    for primitive in 0..primitive_count.min(output.max_primitives) {
        let indices = output.index_slot.as_ref().map(|slot| {
            (0..output.indices_per_primitive)
                .map(|corner| read_index_corner(slot, primitive, corner, data))
                .collect::<Vec<u32>>()
        });
        let mut values = Vec::new();
        for slot in &output.primitive_slot {
            values.push(read_slot(slot, data, primitive));
        }
        let culled = output.primitive_slot.iter().any(|slot| {
            matches!(
                slot.built_in,
                Some(lampas_shader::interface::MeshBuiltIn::CullPrimitive)
            ) && read_slot(slot, data, primitive)[0] != 0.0
        });
        primitives.push(MeshPrimitive {
            primitive,
            indices: indices.unwrap_or_default(),
            values,
            culled,
        });
    }
    Ok(Meshlet {
        meshlet,
        vertex_count,
        primitive_count,
        vertices,
        primitives,
    })
}

fn read_u32s(data: &[u8], offset: usize, count: usize) -> Vec<u32> {
    (0..count)
        .map(|index| {
            let start = offset + index * 4;
            data.get(start..start + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
                .unwrap_or(0)
        })
        .collect()
}

fn read_slot(slot: &OutputSlot, data: &[u8], element: u32) -> [f64; 4] {
    let mut out = [0f64; 4];
    for leaf in slot.leaf.iter().take(1) {
        let base = slot.offset as usize + element as usize * slot.stride as usize;
        let bytes = match leaf.kind {
            LeafKind::Scalar(scalar) => read_scalar(data, base + leaf.offset as usize, scalar),
            LeafKind::Vector { scalar, count } => {
                let mut channels = [0f64; 4];
                for component in 0..count.min(4) {
                    channels[component as usize] = read_scalar(
                        data,
                        base + leaf.offset as usize + component as usize * scalar.size() as usize,
                        scalar,
                    );
                }
                return channels;
            }
        };
        out[0] = bytes;
    }
    out
}

fn read_index_corner(slot: &OutputSlot, primitive: u32, corner: u32, data: &[u8]) -> u32 {
    let Some(leaf) = slot.leaf.first() else {
        return 0;
    };
    let scalar = leaf.kind.scalar();
    let (component, leaf_scalar) = match leaf.kind {
        LeafKind::Scalar(scalar) => (0, scalar),
        LeafKind::Vector { scalar, .. } => (corner, scalar),
    };
    let _ = scalar;
    let base = slot.offset as usize
        + primitive as usize * slot.stride as usize
        + leaf.offset as usize
        + component as usize * leaf_scalar.size() as usize;
    read_scalar(data, base, leaf_scalar) as u32
}

pub fn read_scalar(data: &[u8], offset: usize, scalar: ScalarType) -> f64 {
    let size = scalar.size() as usize;
    let bytes = match data.get(offset..offset + size) {
        Some(bytes) => bytes,
        None => return 0.0,
    };
    match (scalar.kind, scalar.width) {
        (ScalarKind::Float, 32) => {
            f64::from(f32::from_le_bytes(bytes.try_into().expect("four bytes")))
        }
        (ScalarKind::Float, 64) => f64::from_le_bytes(bytes.try_into().expect("eight bytes")),
        (ScalarKind::Float, 16) => f64::from(f16(bytes)),
        (ScalarKind::SignedInt, 4) => {
            let value = bytes[0] & 0x0f;
            f64::from(if value >= 8 {
                value as i8 - 16
            } else {
                value as i8
            })
        }
        (ScalarKind::SignedInt, 2) => {
            let value = bytes[0] & 0x03;
            f64::from(if value >= 2 {
                value as i8 - 4
            } else {
                value as i8
            })
        }
        (ScalarKind::SignedInt, 8) => f64::from(bytes[0] as i8),
        (ScalarKind::SignedInt, 16) => {
            f64::from(i16::from_le_bytes(bytes.try_into().expect("two bytes")))
        }
        (ScalarKind::SignedInt, 32) => {
            f64::from(i32::from_le_bytes(bytes.try_into().expect("four bytes")))
        }
        (ScalarKind::SignedInt, 64) => {
            i64::from_le_bytes(bytes.try_into().expect("eight bytes")) as f64
        }
        (ScalarKind::UnsignedInt, 4) => f64::from(bytes[0] & 0x0f),
        (ScalarKind::UnsignedInt, 2) => f64::from(bytes[0] & 0x03),
        (ScalarKind::UnsignedInt, 8) => f64::from(bytes[0]),
        (ScalarKind::UnsignedInt, 16) => {
            f64::from(u16::from_le_bytes(bytes.try_into().expect("two bytes")))
        }
        (ScalarKind::UnsignedInt, 32) => {
            f64::from(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
        }
        (ScalarKind::UnsignedInt, 64) => {
            u64::from_le_bytes(bytes.try_into().expect("eight bytes")) as f64
        }
        (ScalarKind::Bool, _) => f64::from(u32::from_le_bytes(
            bytes[..4].try_into().expect("four bytes"),
        )),
        (ScalarKind::BFloat16, _) => {
            let bits = u16::from_le_bytes(bytes[..2].try_into().expect("two bytes"));
            f64::from(f32::from_bits(u32::from(bits) << 16))
        }
        (kind, _) if kind.is_float() && kind != ScalarKind::Float => {
            lampas_shader::layout::decode_encoded_float(kind, bytes[0])
        }
        _ => 0.0,
    }
}

fn f16(bytes: &[u8]) -> f32 {
    let bits = u16::from_le_bytes(bytes[..2].try_into().expect("two bytes"));
    let sign = f32::from((bits >> 15) & 1) * -2.0 + 1.0;
    let exponent = (bits >> 10) & 0x1f;
    let mantissa = bits & 0x3ff;
    match exponent {
        0 => sign * (mantissa as f32) * 2f32.powi(-24),
        0x1f => {
            if mantissa == 0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        exponent => sign * (1.0 + mantissa as f32 / 1024.0) * 2f32.powi(exponent as i32 - 15),
    }
}

fn mesh_column_index(geometry: &MeshGeometry, wanted: &[&str], position: bool) -> Option<usize> {
    for (index, column) in geometry.vertex_columns.iter().enumerate() {
        if position
            && matches!(
                column.built_in.as_deref(),
                Some(name) if name == "Position"
            )
        {
            return Some(index);
        }
        let name = column.name.to_lowercase();
        if wanted.iter().any(|key| name.contains(key)) {
            return Some(index);
        }
    }
    None
}

pub fn decode_export_mesh(geometry: &MeshGeometry) -> Option<crate::vsgeom::ExportMesh> {
    use crate::vsgeom::{Primitive, PrimitiveKind};
    let position_index = mesh_column_index(geometry, &["position", "pos"], true)
        .or_else(|| mesh_column_index(geometry, &["position", "pos"], false))?;
    let normal_index = mesh_column_index(geometry, &["normal"], false);
    let uv_index = mesh_column_index(geometry, &["texcoord", "uv"], false);
    let mut key_order: Vec<(u64, u32)> = Vec::new();
    let mut remap: std::collections::BTreeMap<(u64, u32), u32> = std::collections::BTreeMap::new();
    let mut primitive = Vec::new();
    for meshlet in &geometry.meshlets {
        for prim in &meshlet.primitives {
            if prim.indices.is_empty() {
                continue;
            }
            let kind = match prim.indices.len() {
                1 => PrimitiveKind::Point,
                2 => PrimitiveKind::Line,
                _ => PrimitiveKind::Triangle,
            };
            let mut corners = Vec::new();
            for corner in &prim.indices {
                let key = (meshlet.meshlet, *corner);
                if let std::collections::btree_map::Entry::Vacant(entry) = remap.entry(key) {
                    entry.insert(key_order.len() as u32);
                    key_order.push(key);
                }
                corners.push(*remap.get(&key).expect("key inserted"));
            }
            primitive.push(Primitive {
                kind,
                vertex: corners,
            });
        }
    }
    let mut position = Vec::new();
    let mut normal = Vec::new();
    let mut uv = Vec::new();
    for (meshlet_id, vertex_index) in &key_order {
        let meshlet = geometry
            .meshlets
            .iter()
            .find(|candidate| candidate.meshlet == *meshlet_id)?;
        let vertex = meshlet
            .vertices
            .iter()
            .find(|candidate| candidate.vertex == *vertex_index)?;
        let xyz = |column: usize, components: usize| -> Vec<f64> {
            vertex
                .values
                .get(column)
                .map(|values| values[..components.min(values.len())].to_vec())
                .unwrap_or_default()
        };
        let pos = xyz(position_index, 3);
        if pos.len() < 3 {
            return None;
        }
        position.push([pos[0], pos[1], pos[2]]);
        if let Some(column) = normal_index {
            let value = xyz(column, 3);
            if value.len() == 3 {
                normal.push([value[0], value[1], value[2]]);
            }
        }
        if let Some(column) = uv_index {
            let value = xyz(column, 2);
            if value.len() == 2 {
                uv.push([value[0], value[1]]);
            }
        }
    }
    if normal.len() != position.len() {
        normal.clear();
    }
    if uv.len() != position.len() {
        uv.clear();
    }
    Some(crate::vsgeom::ExportMesh {
        position,
        normal,
        uv,
        primitive,
    })
}

pub fn decode_payload(output: &TaskOutput, bytes: &[u8], slot: u64) -> Vec<[f64; 4]> {
    let base = output.slot_offset(slot) as usize + output.payload_offset as usize;
    output
        .payload_leaf
        .iter()
        .map(|leaf| payload_leaf_values(leaf, bytes, base))
        .collect()
}

fn payload_leaf_values(leaf: &OutputLeaf, bytes: &[u8], base: usize) -> [f64; 4] {
    let offset = base + leaf.offset as usize;
    match leaf.kind {
        LeafKind::Scalar(scalar) => [read_scalar(bytes, offset, scalar), 0.0, 0.0, 0.0],
        LeafKind::Vector { scalar, count } => {
            let mut out = [0f64; 4];
            for component in 0..count.min(4) {
                out[component as usize] = read_scalar(
                    bytes,
                    offset + component as usize * scalar.size() as usize,
                    scalar,
                );
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, components: u8) -> MeshColumn {
        MeshColumn {
            name: name.to_owned(),
            location: Some(0),
            built_in: None,
            components,
        }
    }

    fn vertex(vertex: u32, values: [f64; 3]) -> MeshVertex {
        MeshVertex {
            vertex,
            values: vec![[values[0], values[1], values[2], 0.0]],
        }
    }

    fn primitive(primitive: u32, indices: &[u32], culled: bool) -> MeshPrimitive {
        MeshPrimitive {
            primitive,
            indices: indices.to_vec(),
            values: Vec::new(),
            culled,
        }
    }

    #[test]
    fn mesh_analysis_reports_degenerate_culled_and_non_finite_vertices() {
        let geometry = MeshGeometry {
            event: 3,
            vertex_columns: vec![column("position", 3)],
            primitive_columns: Vec::new(),
            meshlets: vec![Meshlet {
                meshlet: 0,
                vertex_count: 4,
                primitive_count: 3,
                vertices: vec![
                    vertex(0, [0.0, 1.0, 2.0]),
                    vertex(1, [f64::NAN, 1.0, 2.0]),
                    vertex(2, [2.0, 1.0, 2.0]),
                    vertex(3, [4.0, 5.0, 6.0]),
                ],
                primitives: vec![
                    primitive(0, &[0, 1, 2], false),
                    primitive(1, &[1, 2, 1], true),
                    primitive(2, &[0, 2, 3], false),
                ],
            }],
        };
        let analysis = geometry.analysis();
        assert_eq!(analysis.topology, Some("triangle-list"));
        assert_eq!(analysis.meshlets, 1);
        assert_eq!(analysis.vertices, 4);
        assert_eq!(analysis.primitives, 3);
        assert_eq!(analysis.degenerate, 1);
        assert_eq!(analysis.culled, 1);
        assert_eq!(analysis.non_finite_vertices, 1);
        let column = &analysis.columns[0];
        assert_eq!(column.finite, 11);
        assert_eq!(column.non_finite, 1);
        assert_eq!(column.min, [Some(0.0), Some(1.0), Some(2.0), None]);
        assert_eq!(column.max, [Some(4.0), Some(5.0), Some(6.0), None]);
    }
}
