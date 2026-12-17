use lampas_shader::dxil::meshout::OutputMirror;
use lampas_shader::dxil::msout::MeshMirrorLayout;
use lampas_shader::meshout::LeafKind;
use lampas_shader::vsout::{VertexMapping, VertexOutput, VertexSlot};

use crate::vsgeom::Error;

pub fn vertex_output(mirror: &OutputMirror) -> VertexOutput {
    let slot = mirror
        .slot
        .iter()
        .map(|slot| {
            let count = u32::from(slot.column_count.max(1)) * u32::from(slot.row_count.max(1));
            let leaf = if slot.scalar.width < 32 {
                (0..count)
                    .map(|component| lampas_shader::meshout::OutputLeaf {
                        path: Vec::new(),
                        offset: component * 4,
                        kind: LeafKind::Scalar(slot.scalar),
                        member_built_in: None,
                    })
                    .collect()
            } else {
                vec![lampas_shader::meshout::OutputLeaf {
                    path: Vec::new(),
                    offset: 0,
                    kind: LeafKind::Vector {
                        scalar: slot.scalar,
                        count,
                    },
                    member_built_in: None,
                }]
            };
            VertexSlot {
                variable: slot.sig_id,
                name: slot.name.clone(),
                location: Some(slot.semantic_index),
                component: None,
                built_in: slot.built_in(),
                flat: false,
                offset: slot.offset,
                leaf,
            }
        })
        .collect();
    VertexOutput {
        stride: mirror.stride,
        slot,
        spec_id: 0,
    }
}

pub fn mapping(span: u32, vertex_base: u32, instance_base: u32) -> VertexMapping {
    VertexMapping {
        span,
        vertex_base,
        instance_base,
    }
}

const D3D_PRIMITIVE_TOPOLOGY_POINTLIST: u32 = 1;
const D3D_PRIMITIVE_TOPOLOGY_LINELIST: u32 = 2;
const D3D_PRIMITIVE_TOPOLOGY_LINESTRIP: u32 = 3;
const D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;
const D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP: u32 = 5;
const D3D_PRIMITIVE_TOPOLOGY_LINELIST_ADJ: u32 = 10;
const D3D_PRIMITIVE_TOPOLOGY_LINESTRIP_ADJ: u32 = 11;
const D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST_ADJ: u32 = 12;
const D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP_ADJ: u32 = 13;
const D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE: u32 = 33;

pub fn export_topology(topology: u32) -> Result<(u32, u32), Error> {
    match topology {
        D3D_PRIMITIVE_TOPOLOGY_POINTLIST => Ok((crate::vsgeom::TOPOLOGY_POINT_LIST, 0)),
        D3D_PRIMITIVE_TOPOLOGY_LINELIST => Ok((crate::vsgeom::TOPOLOGY_LINE_LIST, 0)),
        D3D_PRIMITIVE_TOPOLOGY_LINESTRIP => Ok((crate::vsgeom::TOPOLOGY_LINE_STRIP, 0)),
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST => Ok((crate::vsgeom::TOPOLOGY_TRIANGLE_LIST, 0)),
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP => Ok((crate::vsgeom::TOPOLOGY_TRIANGLE_STRIP, 0)),
        D3D_PRIMITIVE_TOPOLOGY_LINELIST_ADJ => Ok((crate::vsgeom::TOPOLOGY_LINE_LIST_ADJACENCY, 0)),
        D3D_PRIMITIVE_TOPOLOGY_LINESTRIP_ADJ => {
            Ok((crate::vsgeom::TOPOLOGY_LINE_STRIP_ADJACENCY, 0))
        }
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST_ADJ => {
            Ok((crate::vsgeom::TOPOLOGY_TRIANGLE_LIST_ADJACENCY, 0))
        }
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP_ADJ => {
            Ok((crate::vsgeom::TOPOLOGY_TRIANGLE_STRIP_ADJACENCY, 0))
        }
        patch if patch >= D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE => {
            let points = patch - D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE + 1;
            Ok((crate::vsgeom::TOPOLOGY_PATCH_LIST, points))
        }
        other => Err(Error::UnsupportedTopology(other)),
    }
}

fn mesh_column(slot: &lampas_shader::dxil::meshout::SignatureSlot) -> crate::meshgeom::MeshColumn {
    crate::meshgeom::MeshColumn {
        name: slot.name.clone(),
        location: Some(slot.semantic_index),
        built_in: slot.built_in().map(|built_in| format!("{built_in:?}")),
        components: (slot.column_count.max(1) * slot.row_count.max(1)).min(4),
    }
}

fn mesh_slot_values(
    slot: &lampas_shader::dxil::meshout::SignatureSlot,
    bytes: &[u8],
    element_base: usize,
) -> [f64; 4] {
    let mut out = [0f64; 4];
    let scalar = slot.scalar;
    let width = scalar.size().max(4) as usize;
    let components = u32::from(slot.column_count.max(1)) * u32::from(slot.row_count.max(1));
    for component in 0..components.min(4) {
        let offset = element_base + slot.offset as usize + component as usize * width;
        out[component as usize] = crate::meshgeom::read_scalar(bytes, offset, scalar);
    }
    out
}

pub fn decode_mesh_mirror(
    layout: &MeshMirrorLayout,
    bytes: &[u8],
    meshlets: u64,
) -> Result<crate::meshgeom::MeshGeometry, Error> {
    let mut decoded = Vec::new();
    for meshlet in 0..meshlets {
        decoded.push(decode_dxil_meshlet(layout, bytes, meshlet)?);
    }
    let vertex_columns = layout
        .vertex_slot
        .iter()
        .map(mesh_column)
        .collect::<Vec<_>>();
    let primitive_columns = layout
        .primitive_slot
        .iter()
        .map(mesh_column)
        .collect::<Vec<_>>();
    Ok(crate::meshgeom::MeshGeometry {
        event: 0,
        meshlets: decoded,
        vertex_columns,
        primitive_columns,
    })
}

fn decode_dxil_meshlet(
    layout: &MeshMirrorLayout,
    bytes: &[u8],
    meshlet: u64,
) -> Result<crate::meshgeom::Meshlet, Error> {
    let base = layout.meshlet_offset(meshlet) as usize;
    let stride = layout.meshlet_stride as usize;
    let end = base.saturating_add(stride);
    if end > bytes.len() {
        return Err(Error::MeshMirrorTruncated { meshlet });
    }
    let region = &bytes[base..end];
    let count = |offset: usize| -> u32 {
        region
            .get(offset..offset + 4)
            .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
            .unwrap_or(0)
    };
    let vertex_count = count(layout.counts_offset as usize).min(layout.max_vertices);
    let primitive_count = count(layout.counts_offset as usize + 4).min(layout.max_primitives);
    let mut vertices = Vec::new();
    for vertex in 0..vertex_count {
        let element_base = base
            + layout.vertex_data_offset as usize
            + vertex as usize * layout.vertex_stride as usize;
        let mut values = Vec::new();
        for slot in &layout.vertex_slot {
            values.push(mesh_slot_values(slot, bytes, element_base));
        }
        vertices.push(crate::meshgeom::MeshVertex { vertex, values });
    }
    let mut primitives = Vec::new();
    for primitive in 0..primitive_count {
        let index_base = base + layout.indices_offset as usize + primitive as usize * 12;
        let mut indices = Vec::new();
        for corner in 0..layout.indices_per_primitive {
            let offset = index_base + corner as usize * 4;
            indices.push(
                bytes
                    .get(offset..offset + 4)
                    .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
                    .unwrap_or(0),
            );
        }
        let element_base = base
            + layout.primitive_data_offset as usize
            + primitive as usize * layout.primitive_stride as usize;
        let mut values = Vec::new();
        for slot in &layout.primitive_slot {
            values.push(mesh_slot_values(slot, bytes, element_base));
        }
        let culled = layout.primitive_slot.iter().any(|slot| {
            matches!(
                slot.built_in(),
                Some(lampas_shader::interface::MeshBuiltIn::CullPrimitive)
            ) && mesh_slot_values(slot, bytes, element_base)[0] != 0.0
        });
        primitives.push(crate::meshgeom::MeshPrimitive {
            primitive,
            indices,
            values,
            culled,
        });
    }
    Ok(crate::meshgeom::Meshlet {
        meshlet,
        vertex_count,
        primitive_count,
        vertices,
        primitives,
    })
}

pub fn decode_mesh_mirror_obj(
    layout: &MeshMirrorLayout,
    bytes: &[u8],
    meshlets: u64,
) -> Result<Option<crate::vsgeom::ExportMesh>, Error> {
    let geometry = decode_mesh_mirror(layout, bytes, meshlets)?;
    Ok(crate::meshgeom::decode_export_mesh(&geometry))
}
