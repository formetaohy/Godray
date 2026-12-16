use lampas_shader::dxil::meshout::OutputMirror;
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
