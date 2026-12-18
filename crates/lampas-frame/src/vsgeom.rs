use std::fmt::Write;

use lampas_shader::meshout::LeafKind;
use lampas_shader::vsout::{VertexMapping, VertexOutput, VertexSlot};
use thiserror::Error;

use crate::meshgeom::read_scalar;

#[derive(Debug, Error)]
pub enum Error {
    #[error("the vertex extraction output ended before vertex slot {slot} completed")]
    Truncated { slot: u64 },
    #[error("primitive topology {0} cannot be expanded into triangles, lines or points")]
    UnsupportedTopology(u32),
    #[error("the vertex shader exposes no position output to export")]
    MissingPosition,
    #[error("the mesh extraction output ended before meshlet {meshlet} completed")]
    MeshMirrorTruncated { meshlet: u64 },
    #[error("the geometry mirror overflowed its {capacity}-invocation capacity")]
    MirrorOverflow { capacity: u32 },
}

#[derive(Clone, Debug)]
pub struct VertexColumn {
    pub name: String,
    pub location: Option<u32>,
    pub built_in: Option<String>,
    pub components: u8,
    pub floating: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrimitiveKind {
    Point,
    Line,
    Triangle,
}

#[derive(Clone, Debug)]
pub struct Primitive {
    pub kind: PrimitiveKind,
    pub vertex: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct PostVertex {
    pub slot: u32,
    pub values: Vec<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub struct VsGeometry {
    pub columns: Vec<VertexColumn>,
    pub vertex: Vec<PostVertex>,
    pub primitive: Vec<Primitive>,
}

pub const TOPOLOGY_POINT_LIST: u32 = 0;
pub const TOPOLOGY_LINE_LIST: u32 = 1;
pub const TOPOLOGY_LINE_STRIP: u32 = 2;
pub const TOPOLOGY_TRIANGLE_LIST: u32 = 3;
pub const TOPOLOGY_TRIANGLE_STRIP: u32 = 4;
pub const TOPOLOGY_TRIANGLE_FAN: u32 = 5;
pub const TOPOLOGY_LINE_LIST_ADJACENCY: u32 = 6;
pub const TOPOLOGY_LINE_STRIP_ADJACENCY: u32 = 7;
pub const TOPOLOGY_TRIANGLE_LIST_ADJACENCY: u32 = 8;
pub const TOPOLOGY_TRIANGLE_STRIP_ADJACENCY: u32 = 9;
pub const TOPOLOGY_PATCH_LIST: u32 = 10;

const RESTART_SENTINEL: u32 = u32::MAX;

fn column_of(slot: &VertexSlot) -> VertexColumn {
    let leaf = slot.leaf.first();
    let (components, floating) = match leaf.map(|leaf| leaf.kind) {
        Some(LeafKind::Scalar(scalar)) => (
            1u8,
            scalar.kind == lampas_shader::interface::ScalarKind::Float,
        ),
        Some(LeafKind::Vector { scalar, count }) => (
            count.min(4) as u8,
            scalar.kind == lampas_shader::interface::ScalarKind::Float,
        ),
        None => (0, false),
    };
    let built_in = slot
        .built_in
        .or_else(|| slot.leaf.iter().find_map(|leaf| leaf.member_built_in));
    VertexColumn {
        name: slot.name.clone(),
        location: slot.location,
        built_in: built_in.map(|built_in| format!("{built_in:?}")),
        components,
        floating,
    }
}

pub fn read_vertex_slot(
    output: &VertexOutput,
    data: &[u8],
    slot_index: u64,
) -> Result<Vec<Vec<f64>>, Error> {
    let base = output.vertex_offset(slot_index) as usize;
    let stride = output.stride as usize;
    if base.saturating_add(stride) > data.len() {
        return Err(Error::Truncated { slot: slot_index });
    }
    let region = &data[base..base + stride];
    let mut values = Vec::new();
    for slot in &output.slot {
        values.push(read_slot(slot, region));
    }
    Ok(values)
}

fn read_slot(slot: &VertexSlot, region: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    for leaf in &slot.leaf {
        let base = slot.offset as usize + leaf.offset as usize;
        match leaf.kind {
            LeafKind::Scalar(scalar) => {
                out.push(read_scalar(region, base, scalar));
            }
            LeafKind::Vector { scalar, count } => {
                for component in 0..count {
                    out.push(read_scalar(
                        region,
                        base + component as usize * scalar.size() as usize,
                        scalar,
                    ));
                }
            }
        }
    }
    out
}

pub fn slot_of(mapping: &VertexMapping, instance_rel: u32, rel_vertex: u32) -> u32 {
    instance_rel
        .wrapping_mul(mapping.span.max(1))
        .wrapping_add(rel_vertex.wrapping_sub(mapping.vertex_base))
}

fn split_runs(stream: &[u32], restart: bool) -> Vec<Vec<u32>> {
    let mut runs = Vec::new();
    let mut current = Vec::new();
    for index in stream {
        if restart && *index == RESTART_SENTINEL {
            if !current.is_empty() {
                runs.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(*index);
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

pub fn expand_line_strip(stream: &[u32], restart: bool) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    for run in split_runs(stream, restart) {
        for pair in run.windows(2) {
            out.push(pair.to_vec());
        }
    }
    out
}

fn expand_triangle_strip(stream: &[u32], restart: bool) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    for run in split_runs(stream, restart) {
        for (order, window) in run.windows(3).enumerate() {
            if order % 2 != 0 {
                out.push(vec![window[0], window[2], window[1]]);
            } else {
                out.push(window.to_vec());
            }
        }
    }
    out
}

pub fn expand_topology(
    topology: u32,
    stream: &[u32],
    restart: bool,
) -> Result<Vec<Vec<u32>>, Error> {
    expand_topology_with_patches(topology, stream, restart, 0)
}

pub fn expand_topology_with_patches(
    topology: u32,
    stream: &[u32],
    restart: bool,
    patch_control_points: u32,
) -> Result<Vec<Vec<u32>>, Error> {
    if topology == TOPOLOGY_PATCH_LIST {
        let points = usize::try_from(patch_control_points).unwrap_or(0);
        if points < 2 {
            return Err(Error::UnsupportedTopology(topology));
        }
        let mut out = Vec::new();
        for run in split_runs(stream, restart) {
            for patch in run.chunks(points) {
                let corners = if patch.len() < points {
                    let mut padded = patch.to_vec();
                    while padded.len() < points {
                        padded.push(padded[padded.len() - 1]);
                    }
                    padded
                } else {
                    patch.to_vec()
                };
                for edge in corners.windows(2) {
                    out.push(edge.to_vec());
                }
            }
        }
        return Ok(out);
    }
    expand_topology_inner(topology, stream, restart)
}

fn expand_topology_inner(
    topology: u32,
    stream: &[u32],
    restart: bool,
) -> Result<Vec<Vec<u32>>, Error> {
    match topology {
        TOPOLOGY_POINT_LIST => Ok(split_runs(stream, restart)
            .into_iter()
            .flatten()
            .map(|index| vec![index])
            .collect()),
        TOPOLOGY_LINE_LIST => Ok(split_runs(stream, restart)
            .iter()
            .flat_map(|run| {
                run.chunks(2)
                    .filter(|chunk| chunk.len() == 2)
                    .map(|chunk| vec![chunk[0], chunk[1]])
                    .collect::<Vec<_>>()
            })
            .collect()),
        TOPOLOGY_LINE_LIST_ADJACENCY => Ok(split_runs(stream, restart)
            .iter()
            .flat_map(|run| {
                run.chunks(4)
                    .filter(|chunk| chunk.len() >= 3)
                    .map(|chunk| vec![chunk[1], chunk[2]])
                    .collect::<Vec<_>>()
            })
            .collect()),
        TOPOLOGY_LINE_STRIP => Ok(expand_line_strip(stream, restart)),
        TOPOLOGY_LINE_STRIP_ADJACENCY => {
            let mut out = Vec::new();
            for run in split_runs(stream, restart) {
                let mut i = 0usize;
                while 2 * i + 2 < run.len() {
                    out.push(vec![run[2 * i + 1], run[2 * i + 2]]);
                    i += 1;
                }
            }
            Ok(out)
        }
        TOPOLOGY_TRIANGLE_LIST => Ok(split_runs(stream, restart)
            .iter()
            .flat_map(|run| {
                run.chunks(3)
                    .filter(|chunk| chunk.len() == 3)
                    .map(|chunk| vec![chunk[0], chunk[1], chunk[2]])
                    .collect::<Vec<_>>()
            })
            .collect()),
        TOPOLOGY_TRIANGLE_LIST_ADJACENCY => Ok(split_runs(stream, restart)
            .iter()
            .flat_map(|run| {
                run.chunks(6)
                    .filter(|chunk| chunk.len() >= 5)
                    .map(|chunk| vec![chunk[0], chunk[2], chunk[4]])
                    .collect::<Vec<_>>()
            })
            .collect()),
        TOPOLOGY_TRIANGLE_STRIP => Ok(expand_triangle_strip(stream, restart)),
        TOPOLOGY_TRIANGLE_STRIP_ADJACENCY => {
            let mut out = Vec::new();
            for run in split_runs(stream, restart) {
                let mut i = 0usize;
                while 4 * i + 4 < run.len() {
                    if i.is_multiple_of(2) {
                        out.push(vec![run[4 * i], run[4 * i + 2], run[4 * i + 4]]);
                    } else {
                        out.push(vec![run[4 * i + 2], run[4 * i + 4], run[4 * i]]);
                    }
                    i += 1;
                }
            }
            Ok(out)
        }
        TOPOLOGY_TRIANGLE_FAN => {
            let mut out = Vec::new();
            for run in split_runs(stream, restart) {
                if run.len() < 3 {
                    continue;
                }
                for pair in run[1..].windows(2) {
                    out.push(vec![run[0], pair[0], pair[1]]);
                }
            }
            Ok(out)
        }
        other => Err(Error::UnsupportedTopology(other)),
    }
}

pub fn primitive_kind(kind: &[u32]) -> PrimitiveKind {
    match kind.len() {
        1 => PrimitiveKind::Point,
        2 => PrimitiveKind::Line,
        _ => PrimitiveKind::Triangle,
    }
}

#[derive(Clone, Debug)]
pub struct VsDraw {
    pub sub: u32,
    pub indexed: bool,
    pub vertex_count: u32,
    pub index_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
    pub index: Vec<u32>,
}

impl VsDraw {
    pub fn rel_vertex(&self, raw: u32) -> u32 {
        raw.wrapping_add(self.vertex_offset as u32)
    }
}

pub struct ExportMesh {
    pub position: Vec<[f64; 3]>,
    pub normal: Vec<[f64; 3]>,
    pub uv: Vec<[f64; 2]>,
    pub primitive: Vec<Primitive>,
}

fn channel(row: &[Vec<f64>], column: usize, component: usize) -> f64 {
    row.get(column)
        .and_then(|leaf| leaf.get(component))
        .copied()
        .unwrap_or(0.0)
}

fn attribute_column(output: &VertexOutput, wanted: &[&str]) -> Option<usize> {
    let lowered: Vec<String> = output
        .slot
        .iter()
        .map(|slot| slot.name.to_lowercase())
        .collect();
    for (index, name) in lowered.iter().enumerate() {
        if wanted.iter().any(|key| name.contains(key)) {
            return Some(index);
        }
    }
    None
}

pub fn position_column(output: &VertexOutput) -> Option<usize> {
    output
        .slot
        .iter()
        .position(|slot| {
            slot.built_in == Some(lampas_shader::interface::MeshBuiltIn::Position)
                || slot.leaf.iter().any(|leaf| {
                    leaf.member_built_in == Some(lampas_shader::interface::MeshBuiltIn::Position)
                })
        })
        .or_else(|| attribute_column(output, &["position", "pos"]))
}

#[allow(clippy::too_many_arguments)]
pub fn decode_export_mesh(
    output: &VertexOutput,
    bytes: &[u8],
    mapping: &VertexMapping,
    topology: u32,
    restart: bool,
    draws: &[VsDraw],
    instance: u32,
    patch_control_points: u32,
) -> Result<ExportMesh, Error> {
    let mut slots: Vec<u32> = Vec::new();
    let mut primitive = Vec::new();
    for draw in draws {
        if instance >= draw.instance_count.max(1) {
            continue;
        }
        let stream: Vec<u32> = if draw.indexed {
            draw.index.clone()
        } else {
            (0..draw.vertex_count).collect()
        };
        let expanded = expand_topology_with_patches(
            topology,
            &stream,
            restart && draw.indexed,
            patch_control_points,
        )?;
        for corners in expanded {
            if corners.contains(&RESTART_SENTINEL) {
                continue;
            }
            primitive.push(Primitive {
                kind: primitive_kind(&corners),
                vertex: corners
                    .iter()
                    .map(|index| {
                        let rel = if draw.indexed {
                            draw.rel_vertex(*index)
                        } else {
                            draw.first_vertex.wrapping_add(*index)
                        };
                        slot_of(
                            mapping,
                            draw.first_instance
                                .wrapping_add(instance)
                                .wrapping_sub(mapping.instance_base),
                            rel,
                        )
                    })
                    .collect(),
            });
        }
    }
    for primitive_entry in &primitive {
        for slot in &primitive_entry.vertex {
            if !slots.iter().any(|existing| existing == slot) {
                slots.push(*slot);
            }
        }
    }
    slots.sort_unstable();
    let mut remap: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
    let mut values: Vec<Vec<Vec<f64>>> = Vec::new();
    for (ordinal, slot) in slots.iter().enumerate() {
        remap.insert(*slot, ordinal as u32);
        values.push(read_vertex_slot(output, bytes, u64::from(*slot))?);
    }
    for primitive_entry in primitive.iter_mut() {
        for vertex in primitive_entry.vertex.iter_mut() {
            *vertex = *remap
                .get(vertex)
                .expect("every exported vertex was collected");
        }
    }
    let position_index = position_column(output);
    let normal_index = attribute_column(output, &["normal"]);
    let uv_index = attribute_column(output, &["texcoord", "uv"]);
    let position_index = position_index.ok_or(Error::MissingPosition)?;
    let mut position = Vec::new();
    let mut normal = Vec::new();
    let mut uv = Vec::new();
    for row in values.iter() {
        position.push([
            channel(row, position_index, 0),
            channel(row, position_index, 1),
            channel(row, position_index, 2),
        ]);
        if let Some(column) = normal_index {
            normal.push([
                channel(row, column, 0),
                channel(row, column, 1),
                channel(row, column, 2),
            ]);
        }
        if let Some(column) = uv_index {
            uv.push([channel(row, column, 0), channel(row, column, 1)]);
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

pub fn columns_of(output: &VertexOutput) -> Vec<VertexColumn> {
    output.slot.iter().map(column_of).collect()
}

#[allow(clippy::too_many_arguments)]
pub fn decode_export_cage(
    stride: u32,
    slots: &[lampas_shader::vsout::VertexSlot],
    bytes: &[u8],
    patches: u32,
    output_vertices: u32,
) -> Result<ExportMesh, Error> {
    let control_points = output_vertices.max(1);
    let total = u64::from(patches) * u64::from(control_points);
    let mut primitive = Vec::new();
    for patch in 0..patches {
        let base = u64::from(patch) * u64::from(control_points);
        for control_point in 0..control_points.saturating_sub(1) {
            let a = base + u64::from(control_point);
            primitive.push(Primitive {
                kind: PrimitiveKind::Line,
                vertex: vec![a as u32, (a + 1) as u32],
            });
        }
        if control_points > 2 {
            let last = base + u64::from(control_points) - 1;
            primitive.push(Primitive {
                kind: PrimitiveKind::Line,
                vertex: vec![last as u32, base as u32],
            });
        }
    }
    let pseudo = VertexOutput {
        stride,
        slot: slots.to_vec(),
        spec_id: 0,
    };
    let mut values: Vec<Vec<Vec<f64>>> = Vec::new();
    for slot in 0..total {
        values.push(read_vertex_slot(&pseudo, bytes, slot)?);
    }
    let position_index = position_column(&pseudo).ok_or(Error::MissingPosition)?;
    let normal_index = attribute_column(&pseudo, &["normal"]);
    let uv_index = attribute_column(&pseudo, &["texcoord", "uv"]);
    let mut position = Vec::new();
    let mut normal = Vec::new();
    let mut uv = Vec::new();
    for row in values.iter() {
        position.push([
            channel(row, position_index, 0),
            channel(row, position_index, 1),
            channel(row, position_index, 2),
        ]);
        if let Some(column) = normal_index {
            normal.push([
                channel(row, column, 0),
                channel(row, column, 1),
                channel(row, column, 2),
            ]);
        }
        if let Some(column) = uv_index {
            uv.push([channel(row, column, 0), channel(row, column, 1)]);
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

impl ExportMesh {
    pub fn append(&mut self, other: ExportMesh) {
        if self.position.is_empty() {
            *self = other;
            return;
        }
        let offset = self.position.len() as u32;
        let self_len = self.position.len();
        let other_len = other.position.len();
        let mut other = other;
        if self.uv.is_empty() && !other.uv.is_empty() {
            self.uv.resize(self_len, [0.0; 2]);
        }
        if !self.uv.is_empty() && other.uv.is_empty() {
            other.uv.resize(other_len, [0.0; 2]);
        }
        if self.normal.is_empty() && !other.normal.is_empty() {
            self.normal.resize(self_len, [0.0; 3]);
        }
        if !self.normal.is_empty() && other.normal.is_empty() {
            other.normal.resize(other_len, [0.0; 3]);
        }
        self.position.extend(other.position);
        self.uv.extend(other.uv);
        self.normal.extend(other.normal);
        for primitive in other.primitive {
            self.primitive.push(Primitive {
                kind: primitive.kind,
                vertex: primitive
                    .vertex
                    .into_iter()
                    .map(|vertex| vertex + offset)
                    .collect(),
            });
        }
    }

    pub fn write_obj(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "o mesh");
        for position in &self.position {
            let _ = writeln!(out, "v {} {} {}", position[0], position[1], position[2]);
        }
        for uv in &self.uv {
            let _ = writeln!(out, "vt {} {}", uv[0], uv[1]);
        }
        for normal in &self.normal {
            let _ = writeln!(out, "vn {} {} {}", normal[0], normal[1], normal[2]);
        }
        for primitive in &self.primitive {
            let tag = match primitive.kind {
                PrimitiveKind::Point => "p",
                PrimitiveKind::Line => "l",
                PrimitiveKind::Triangle => "f",
            };
            let mut corners = Vec::new();
            for vertex in &primitive.vertex {
                let index = usize::try_from(*vertex).unwrap_or(0) + 1;
                let uv = if self.uv.len() > *vertex as usize {
                    index
                } else {
                    0
                };
                let normal = if self.normal.len() > *vertex as usize {
                    index
                } else {
                    0
                };
                corners.push(match (uv, normal) {
                    (0, 0) => index.to_string(),
                    (uv, 0) => format!("{index}/{uv}"),
                    (0, normal) => format!("{index}//{normal}"),
                    (uv, normal) => format!("{index}/{uv}/{normal}"),
                });
            }
            let _ = writeln!(out, "{tag} {}", corners.join(" "));
        }
        out
    }
}
