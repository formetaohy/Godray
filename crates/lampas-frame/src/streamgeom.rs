use lampas_shader::dxbc::signature::{
    ComponentKind, SYSTEM_VALUE_CLIP_DISTANCE, SYSTEM_VALUE_CULL_DISTANCE, SYSTEM_VALUE_POSITION,
    SYSTEM_VALUE_PRIMITIVE_ID, SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX,
    SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX, Signature, StreamOutputLayout, vertex_attributes,
};
use lampas_shader::interface::MeshBuiltIn;
use lampas_shader::meshout::{LeafKind, OutputLeaf};
use lampas_shader::vsout::{VertexOutput, VertexSlot};

use crate::vsgeom::{Error, ExportMesh, Primitive, PrimitiveKind, position_column};

fn built_in_of(system_value: u32) -> Option<MeshBuiltIn> {
    match system_value {
        SYSTEM_VALUE_POSITION => Some(MeshBuiltIn::Position),
        SYSTEM_VALUE_PRIMITIVE_ID => Some(MeshBuiltIn::PrimitiveId),
        SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX => Some(MeshBuiltIn::Layer),
        SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX => Some(MeshBuiltIn::ViewportIndex),
        SYSTEM_VALUE_CULL_DISTANCE => Some(MeshBuiltIn::CullDistance),
        SYSTEM_VALUE_CLIP_DISTANCE => Some(MeshBuiltIn::ClipDistance),
        _ => None,
    }
}

pub fn stream_vertex_output(signature: &Signature, layout: &StreamOutputLayout) -> VertexOutput {
    let attribute = vertex_attributes(signature, layout);
    let slot = attribute
        .iter()
        .enumerate()
        .map(|(variable, attribute)| {
            let scalar = attribute.component.scalar();
            let name = if attribute.index == 0 {
                attribute.semantic.clone()
            } else {
                format!("{}{}", attribute.semantic, attribute.index)
            };
            VertexSlot {
                variable: variable as u32,
                name,
                location: None,
                component: None,
                built_in: built_in_of(attribute.system_value),
                flat: matches!(
                    attribute.component,
                    ComponentKind::SignedInt | ComponentKind::UnsignedInt
                ),
                offset: attribute.offset,
                leaf: vec![OutputLeaf {
                    path: vec![],
                    offset: 0,
                    kind: LeafKind::Vector {
                        scalar,
                        count: u32::from(attribute.component_count),
                    },
                    member_built_in: None,
                }],
            }
        })
        .collect();
    VertexOutput {
        stride: layout.stride,
        slot,
        spec_id: 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreamTopology {
    PointList,
    LineList,
    TriangleList,
}

impl StreamTopology {
    pub fn vertices_per_primitive(self) -> u32 {
        match self {
            StreamTopology::PointList => 1,
            StreamTopology::LineList => 2,
            StreamTopology::TriangleList => 3,
        }
    }

    pub fn exact(self, vertices: u32) -> bool {
        vertices.is_multiple_of(self.vertices_per_primitive())
    }
}

fn primitive_kind(vertices: usize) -> PrimitiveKind {
    match vertices {
        1 => PrimitiveKind::Point,
        2 => PrimitiveKind::Line,
        _ => PrimitiveKind::Triangle,
    }
}

fn instance_block(
    vertices: u32,
    vertices_per_instance: u64,
    instances: u32,
    instance: u32,
) -> Result<(u64, u64), Error> {
    let per_instance = vertices_per_instance.max(1);
    if vertices == 0
        || instances == 0
        || instance >= instances
        || per_instance * u64::from(instances) != u64::from(vertices)
    {
        return Err(Error::Truncated {
            slot: u64::from(vertices),
        });
    }
    Ok((per_instance * u64::from(instance), per_instance))
}

#[allow(clippy::too_many_arguments)]
pub fn decode_stream_mesh(
    output: &VertexOutput,
    bytes: &[u8],
    vertices: u32,
    topology: StreamTopology,
    vertices_per_instance: u64,
    instances: u32,
    instance: u32,
) -> Result<ExportMesh, Error> {
    let (base, count) = instance_block(vertices, vertices_per_instance, instances, instance)?;
    if !topology.exact(u32::try_from(count).unwrap_or(0)) {
        return Err(Error::Truncated {
            slot: u64::from(vertices),
        });
    }
    let width = topology.vertices_per_primitive() as usize;
    let mut rows: Vec<Vec<Vec<f64>>> = Vec::new();
    let mut primitive = Vec::new();
    for corners in (0..count).collect::<Vec<u64>>().chunks_exact(width) {
        let mut vertex = Vec::with_capacity(corners.len());
        for slot in corners {
            rows.push(crate::vsgeom::read_vertex_slot(output, bytes, base + slot)?);
            vertex.push(rows.len() as u32 - 1);
        }
        primitive.push(Primitive {
            kind: primitive_kind(vertex.len()),
            vertex,
        });
    }
    assemble_mesh(output, &rows, primitive)
}

pub fn decode_control_cage(
    output: &VertexOutput,
    bytes: &[u8],
    vertices: u32,
    control_points: u32,
    instances: u32,
    instance: u32,
) -> Result<ExportMesh, Error> {
    let control_points = u64::from(control_points.max(1));
    let per_instance_total = instance_block(
        vertices,
        u64::from(vertices) / u64::from(instances.max(1)),
        instances,
        instance,
    )?;
    let (base, per_instance) = per_instance_total;
    if !per_instance.is_multiple_of(control_points) {
        return Err(Error::Truncated {
            slot: u64::from(vertices),
        });
    }
    let patches = per_instance / control_points;
    let mut rows: Vec<Vec<Vec<f64>>> = Vec::new();
    let mut seen: std::collections::BTreeMap<u64, u32> = std::collections::BTreeMap::new();
    let mut primitive = Vec::new();
    for patch in 0..patches {
        let patch_base = base + patch * control_points;
        for corner in 0..control_points {
            let mut vertex = Vec::with_capacity(2);
            for slot in [
                patch_base + corner,
                patch_base + (corner + 1) % control_points,
            ] {
                let index = match seen.get(&slot) {
                    Some(existing) => *existing,
                    None => {
                        let index = rows.len() as u32;
                        rows.push(crate::vsgeom::read_vertex_slot(output, bytes, slot)?);
                        seen.insert(slot, index);
                        index
                    }
                };
                vertex.push(index);
            }
            primitive.push(Primitive {
                kind: PrimitiveKind::Line,
                vertex,
            });
        }
    }
    assemble_mesh(output, &rows, primitive)
}

pub(crate) fn assemble_mesh(
    output: &VertexOutput,
    rows: &[Vec<Vec<f64>>],
    primitive: Vec<Primitive>,
) -> Result<ExportMesh, Error> {
    let position_index = position_column(output).ok_or(Error::MissingPosition)?;
    let normal_index = output
        .slot
        .iter()
        .position(|slot| slot.name.to_lowercase().contains("normal"));
    let uv_index = output.slot.iter().position(|slot| {
        let name = slot.name.to_lowercase();
        name.contains("texcoord") || name.contains("uv")
    });
    let channel = |row: &[Vec<f64>], column: usize, component: usize| -> f64 {
        row.get(column)
            .and_then(|leaf| leaf.get(component))
            .copied()
            .unwrap_or(0.0)
    };
    let mut position = Vec::new();
    let mut normal = Vec::new();
    let mut uv = Vec::new();
    for row in rows {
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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_shader::dxbc::signature::{
        ComponentKind, Signature, SignatureParameter, StreamOutputEntry,
    };

    fn output() -> VertexOutput {
        stream_vertex_output(
            &Signature {
                parameter: vec![
                    SignatureParameter {
                        semantic: "SV_Position".to_owned(),
                        index: 0,
                        system_value: SYSTEM_VALUE_POSITION,
                        component: ComponentKind::Float,
                        register: 0,
                        mask: 0x0f,
                        written_mask: 0x0f,
                        stream: 0,
                    },
                    SignatureParameter {
                        semantic: "TEXCOORD".to_owned(),
                        index: 0,
                        system_value: 0,
                        component: ComponentKind::Float,
                        register: 1,
                        mask: 0x03,
                        written_mask: 0x03,
                        stream: 0,
                    },
                ],
            },
            &StreamOutputLayout {
                stride: 24,
                entry: vec![
                    StreamOutputEntry {
                        semantic: "SV_Position".to_owned(),
                        index: 0,
                        start_component: 0,
                        component_count: 4,
                        register: 0,
                    },
                    StreamOutputEntry {
                        semantic: "TEXCOORD".to_owned(),
                        index: 0,
                        start_component: 0,
                        component_count: 2,
                        register: 1,
                    },
                ],
            },
        )
    }

    fn vertex(position: [f32; 4], uv: [f32; 2]) -> Vec<u8> {
        let mut out = Vec::new();
        for value in position {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for value in uv {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    #[test]
    fn stream_vertex_output_maps_system_values_and_stride() {
        let output = output();
        assert_eq!(output.stride, 24);
        assert_eq!(output.slot.len(), 2);
        assert_eq!(output.slot[0].built_in, Some(MeshBuiltIn::Position));
        assert_eq!(output.slot[0].offset, 0);
        assert_eq!(output.slot[1].offset, 16);
    }

    #[test]
    fn decodes_triangle_list_for_one_instance() {
        let mut bytes = Vec::new();
        bytes.extend(vertex([0.0, 0.0, 0.0, 1.0], [0.0, 0.0]));
        bytes.extend(vertex([1.0, 0.0, 0.0, 1.0], [1.0, 0.0]));
        bytes.extend(vertex([0.0, 1.0, 0.0, 1.0], [0.0, 1.0]));
        let output = output();
        let mesh = decode_stream_mesh(&output, &bytes, 3, StreamTopology::TriangleList, 3, 1, 0)
            .expect("decodes");
        assert_eq!(mesh.primitive.len(), 1);
        assert_eq!(mesh.primitive[0].kind, PrimitiveKind::Triangle);
        assert_eq!(mesh.position.len(), 3);
        assert_eq!(mesh.uv.len(), 3);
        assert_eq!(mesh.position[1], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn instance_selection_slices_vertices_per_instance() {
        let mut bytes = Vec::new();
        for base in 0..2u32 {
            let shift = base as f32;
            bytes.extend(vertex([shift, 0.0, 0.0, 1.0], [0.0, 0.0]));
            bytes.extend(vertex([shift + 1.0, 0.0, 0.0, 1.0], [1.0, 0.0]));
            bytes.extend(vertex([shift, 1.0, 0.0, 1.0], [0.0, 1.0]));
        }
        let output = output();
        let mesh = decode_stream_mesh(&output, &bytes, 6, StreamTopology::TriangleList, 3, 2, 1)
            .expect("decodes");
        assert_eq!(mesh.primitive.len(), 1);
        assert_eq!(mesh.position.len(), 3);
        assert_eq!(mesh.position[0], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn control_cage_groups_instances_and_patches() {
        let mut bytes = Vec::new();
        for instance in 0..2u32 {
            for point in 0..4u32 {
                let value = (instance * 10 + point) as f32;
                bytes.extend(vertex([value, 0.0, 0.0, 1.0], [0.0, 0.0]));
            }
        }
        let output = output();
        let mesh = decode_control_cage(&output, &bytes, 8, 4, 2, 1).expect("cage decodes");
        assert_eq!(mesh.primitive.len(), 4);
        assert_eq!(mesh.position.len(), 4);
        assert_eq!(mesh.position[0], [10.0, 0.0, 0.0]);
        assert_eq!(mesh.position[3], [13.0, 0.0, 0.0]);
    }

    #[test]
    fn rejects_unmatched_instance_totals() {
        let output = output();
        let bytes = vec![0u8; 24 * 3];
        assert!(
            decode_stream_mesh(&output, &bytes, 3, StreamTopology::TriangleList, 2, 2, 0).is_err()
        );
        assert!(
            decode_stream_mesh(&output, &bytes, 3, StreamTopology::TriangleList, 3, 1, 1).is_err()
        );
    }
}
