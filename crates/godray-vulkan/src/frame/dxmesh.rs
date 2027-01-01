use godray_shader::dxil::meshout::OutputMirror;
use godray_shader::dxil::msout::MeshMirrorLayout;
use godray_shader::meshout::LeafKind;
use godray_shader::vsout::{VertexMapping, VertexOutput, VertexSlot};

use crate::frame::vsgeom::Error;

pub fn vertex_output(mirror: &OutputMirror) -> VertexOutput {
    let slot = mirror
        .slot
        .iter()
        .map(|slot| {
            let count = u32::from(slot.column_count.max(1)) * u32::from(slot.row_count.max(1));
            let leaf = if slot.scalar.width < 32 {
                (0..count)
                    .map(|component| godray_shader::meshout::OutputLeaf {
                        path: Vec::new(),
                        offset: component * 4,
                        kind: LeafKind::Scalar(slot.scalar),
                        member_built_in: None,
                    })
                    .collect()
            } else {
                vec![godray_shader::meshout::OutputLeaf {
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

use crate::frame::vsgeom::{ExportMesh, Primitive, PrimitiveKind, read_vertex_slot};

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

pub fn decode_geometry_mirror(
    mirror: &OutputMirror,
    bytes: &[u8],
    max_vertices: u32,
    ticketed: bool,
    capacity: u32,
    data_offset: u32,
    metadata_offset: u32,
    output_topology: u32,
) -> Result<ExportMesh, Error> {
    if !matches!(output_topology, 1..=5) {
        return Err(Error::UnsupportedTopology(output_topology));
    }
    let output = vertex_output(mirror);
    let mut rows: Vec<Vec<Vec<f64>>> = Vec::new();
    let mut primitives: Vec<Primitive> = Vec::new();
    let invocations = if ticketed {
        let cursor = read_u32(
            bytes,
            godray_shader::dxil::meshout::GEOMETRY_CURSOR_OFFSET as usize,
        )
        .ok_or(Error::Truncated { slot: 0 })?;
        let overflow = read_u32(
            bytes,
            godray_shader::dxil::meshout::GEOMETRY_OVERFLOW_OFFSET as usize,
        )
        .ok_or(Error::Truncated { slot: 0 })?;
        if overflow != 0 || cursor > capacity {
            return Err(Error::MirrorOverflow { capacity });
        }
        cursor
    } else {
        capacity
    };
    let slots = if ticketed {
        u64::from(capacity) + 1
    } else {
        u64::from(capacity)
    } * u64::from(max_vertices);
    let metadata_base = metadata_offset as usize;
    if bytes.len() < metadata_base
        || metadata_base
            .checked_add((slots as usize).saturating_mul(4))
            .is_none_or(|end| end > bytes.len())
        || bytes.len() < data_offset as usize
    {
        return Err(Error::Truncated { slot: slots });
    }
    let data = &bytes[data_offset as usize..];
    for primitive in 0..invocations {
        let mut run: Vec<u32> = Vec::new();
        let flush = |run: &mut Vec<u32>, primitives: &mut Vec<Primitive>| {
            let vertices = std::mem::take(run);
            match output_topology {
                1 => {
                    for vertex in vertices {
                        primitives.push(Primitive {
                            kind: PrimitiveKind::Point,
                            vertex: vec![vertex],
                        });
                    }
                }
                2 => {
                    for chunk in vertices.as_chunks::<2>().0 {
                        primitives.push(Primitive {
                            kind: PrimitiveKind::Line,
                            vertex: chunk.to_vec(),
                        });
                    }
                }
                3 => {
                    for pair in vertices.windows(2) {
                        primitives.push(Primitive {
                            kind: PrimitiveKind::Line,
                            vertex: pair.to_vec(),
                        });
                    }
                }
                4 => {
                    for chunk in vertices.as_chunks::<3>().0 {
                        primitives.push(Primitive {
                            kind: PrimitiveKind::Triangle,
                            vertex: chunk.to_vec(),
                        });
                    }
                }
                5 => {
                    for (order, window) in vertices.windows(3).enumerate() {
                        let corners = if order % 2 != 0 {
                            vec![window[0], window[2], window[1]]
                        } else {
                            window.to_vec()
                        };
                        primitives.push(Primitive {
                            kind: PrimitiveKind::Triangle,
                            vertex: corners,
                        });
                    }
                }
                _ => {}
            }
        };
        for emit in 0..max_vertices {
            let slot = u64::from(primitive) * u64::from(max_vertices) + u64::from(emit);
            let meta = metadata_base + slot as usize * 4;
            let flags = read_u32(bytes, meta).ok_or(Error::Truncated { slot })?;
            if flags & godray_shader::dxil::meshout::GEOMETRY_META_EMITTED == 0 {
                continue;
            }
            let row = read_vertex_slot(&output, data, slot)?;
            rows.push(row);
            run.push(rows.len() as u32 - 1);
            if flags & godray_shader::dxil::meshout::GEOMETRY_META_CUT_AFTER != 0 {
                flush(&mut run, &mut primitives);
            }
        }
        flush(&mut run, &mut primitives);
    }
    crate::frame::streamgeom::assemble_mesh(&output, &rows, primitives)
}

pub fn mapping(
    span: u32,
    vertex_base: u32,
    instance_base: u32,
    instance_span: u32,
) -> VertexMapping {
    VertexMapping {
        span,
        vertex_base,
        instance_base,
        instance_span,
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
        D3D_PRIMITIVE_TOPOLOGY_POINTLIST => Ok((crate::frame::vsgeom::TOPOLOGY_POINT_LIST, 0)),
        D3D_PRIMITIVE_TOPOLOGY_LINELIST => Ok((crate::frame::vsgeom::TOPOLOGY_LINE_LIST, 0)),
        D3D_PRIMITIVE_TOPOLOGY_LINESTRIP => Ok((crate::frame::vsgeom::TOPOLOGY_LINE_STRIP, 0)),
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST => {
            Ok((crate::frame::vsgeom::TOPOLOGY_TRIANGLE_LIST, 0))
        }
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP => {
            Ok((crate::frame::vsgeom::TOPOLOGY_TRIANGLE_STRIP, 0))
        }
        D3D_PRIMITIVE_TOPOLOGY_LINELIST_ADJ => {
            Ok((crate::frame::vsgeom::TOPOLOGY_LINE_LIST_ADJACENCY, 0))
        }
        D3D_PRIMITIVE_TOPOLOGY_LINESTRIP_ADJ => {
            Ok((crate::frame::vsgeom::TOPOLOGY_LINE_STRIP_ADJACENCY, 0))
        }
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST_ADJ => {
            Ok((crate::frame::vsgeom::TOPOLOGY_TRIANGLE_LIST_ADJACENCY, 0))
        }
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP_ADJ => {
            Ok((crate::frame::vsgeom::TOPOLOGY_TRIANGLE_STRIP_ADJACENCY, 0))
        }
        patch if patch >= D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE => {
            let points = patch - D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE + 1;
            Ok((crate::frame::vsgeom::TOPOLOGY_PATCH_LIST, points))
        }
        other => Err(Error::UnsupportedTopology(other)),
    }
}

fn mesh_column(
    slot: &godray_shader::dxil::meshout::SignatureSlot,
) -> crate::frame::meshgeom::MeshColumn {
    crate::frame::meshgeom::MeshColumn {
        name: slot.name.clone(),
        location: Some(slot.semantic_index),
        built_in: slot.built_in().map(|built_in| format!("{built_in:?}")),
        components: (slot.column_count.max(1) * slot.row_count.max(1)).min(4),
    }
}

fn mesh_slot_values(
    slot: &godray_shader::dxil::meshout::SignatureSlot,
    bytes: &[u8],
    element_base: usize,
) -> [f64; 4] {
    let mut out = [0f64; 4];
    let scalar = slot.scalar;
    let width = scalar.size().max(4) as usize;
    let components = u32::from(slot.column_count.max(1)) * u32::from(slot.row_count.max(1));
    for component in 0..components.min(4) {
        let offset = element_base + slot.offset as usize + component as usize * width;
        out[component as usize] = crate::frame::meshgeom::read_scalar(bytes, offset, scalar);
    }
    out
}

pub fn decode_mesh_mirror(
    layout: &MeshMirrorLayout,
    bytes: &[u8],
    meshlets: u64,
) -> Result<crate::frame::meshgeom::MeshGeometry, Error> {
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
    Ok(crate::frame::meshgeom::MeshGeometry {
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
) -> Result<crate::frame::meshgeom::Meshlet, Error> {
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
        vertices.push(crate::frame::meshgeom::MeshVertex { vertex, values });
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
                Some(godray_shader::interface::MeshBuiltIn::CullPrimitive)
            ) && mesh_slot_values(slot, bytes, element_base)[0] != 0.0
        });
        primitives.push(crate::frame::meshgeom::MeshPrimitive {
            primitive,
            indices,
            values,
            culled,
        });
    }
    Ok(crate::frame::meshgeom::Meshlet {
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
) -> Result<Option<crate::frame::vsgeom::ExportMesh>, Error> {
    let geometry = decode_mesh_mirror(layout, bytes, meshlets)?;
    Ok(crate::frame::meshgeom::decode_export_mesh(&geometry))
}
