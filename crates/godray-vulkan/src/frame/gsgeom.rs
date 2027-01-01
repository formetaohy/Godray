use std::collections::BTreeMap;

use godray_shader::gsout::{
    CURSOR_OFFSET, CUT_BIT, GeometryTopology, InstrumentedGeometry, RECORD_BASE_OFFSET,
    RECORD_DATA_OFFSET, RECORD_INSTANCE_OFFSET, RECORD_INVOCATION_OFFSET, RECORD_ORDINAL_OFFSET,
    RECORD_PRIMITIVE_OFFSET,
};
use godray_shader::meshout::LeafKind;
use thiserror::Error;

use crate::frame::meshgeom::read_scalar;
use crate::frame::vsgeom::{ExportMesh, Primitive, PrimitiveKind};

#[derive(Debug, Error)]
pub enum Error {
    #[error("geometry extraction output ended before record {record} completed")]
    Truncated { record: u64 },
    #[error("the geometry shader exposes no position output to export")]
    MissingPosition,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct InvocationKey {
    pub instance: u32,
    pub primitive: u32,
    pub invocation: u32,
}

#[derive(Clone, Debug)]
pub struct EmittedVertex {
    pub key: InvocationKey,
    pub ordinal: u32,
    pub cut: bool,
    pub record: u32,
    pub values: Vec<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub struct GeometryStream {
    pub columns: Vec<crate::frame::vsgeom::VertexColumn>,
    pub vertex: Vec<EmittedVertex>,
    pub records: u32,
    pub capacity: u32,
}

impl GeometryStream {
    pub fn truncated(&self) -> bool {
        self.records > self.capacity
    }
}

fn read_u32(data: &[u8], offset: usize) -> u32 {
    data.get(offset..offset + 4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
        .unwrap_or(0)
}

fn read_record_values(
    slot_entries: &[godray_shader::vsout::VertexSlot],
    record: &[u8],
) -> Vec<Vec<f64>> {
    let mut row = Vec::new();
    for slot in slot_entries {
        let mut components = Vec::new();
        for leaf in &slot.leaf {
            let base = RECORD_DATA_OFFSET as usize + slot.offset as usize + leaf.offset as usize;
            match leaf.kind {
                LeafKind::Scalar(scalar) => {
                    components.push(read_scalar(record, base, scalar));
                }
                LeafKind::Vector { scalar, count } => {
                    for component in 0..count {
                        components.push(read_scalar(
                            record,
                            base + component as usize * scalar.size() as usize,
                            scalar,
                        ));
                    }
                }
            }
        }
        row.push(components);
    }
    row
}

pub fn decode_geometry(
    output: &InstrumentedGeometry,
    bytes: &[u8],
) -> Result<GeometryStream, Error> {
    let record_bytes = output.record_bytes as usize;
    let written = read_u32(bytes, CURSOR_OFFSET as usize);
    let capacity = bytes
        .len()
        .saturating_sub(RECORD_BASE_OFFSET as usize)
        .checked_div(record_bytes.max(1))
        .unwrap_or(0) as u32;
    let count = written.min(capacity);
    let mut vertex = Vec::new();
    for index in 0..count {
        let base = RECORD_BASE_OFFSET as usize + index as usize * record_bytes;
        let end = base.saturating_add(record_bytes);
        if end > bytes.len() {
            return Err(Error::Truncated {
                record: u64::from(index),
            });
        }
        let record = &bytes[base..end];
        let ordinal_word = read_u32(record, RECORD_ORDINAL_OFFSET as usize);
        let cut = ordinal_word & CUT_BIT != 0;
        vertex.push(EmittedVertex {
            key: InvocationKey {
                instance: read_u32(record, RECORD_INSTANCE_OFFSET as usize),
                primitive: read_u32(record, RECORD_PRIMITIVE_OFFSET as usize),
                invocation: read_u32(record, RECORD_INVOCATION_OFFSET as usize),
            },
            ordinal: ordinal_word & !CUT_BIT,
            cut,
            record: index,
            values: read_record_values(&output.slot, record),
        });
    }
    let columns = crate::frame::vsgeom::columns_of(&godray_shader::vsout::VertexOutput {
        stride: output.stride,
        slot: output.slot.clone(),
        spec_id: output.spec_id,
    });
    Ok(GeometryStream {
        columns,
        vertex,
        records: written,
        capacity,
    })
}

pub fn expand_run(topology: GeometryTopology, run: &[u32]) -> Vec<Vec<u32>> {
    match topology {
        GeometryTopology::Point => run.iter().map(|index| vec![*index]).collect(),
        GeometryTopology::LineStrip => run.windows(2).map(<[u32]>::to_vec).collect(),
        GeometryTopology::TriangleStrip => run
            .windows(3)
            .enumerate()
            .map(|(order, window)| {
                if order % 2 != 0 {
                    vec![window[0], window[2], window[1]]
                } else {
                    window.to_vec()
                }
            })
            .collect(),
    }
}

pub fn decode_export_geometry(
    output: &InstrumentedGeometry,
    bytes: &[u8],
    instance: u32,
) -> Result<(ExportMesh, GeometryStream), Error> {
    let stream = decode_geometry(output, bytes)?;
    let mut remap: BTreeMap<u32, u32> = BTreeMap::new();
    let mut rows: Vec<Vec<Vec<f64>>> = Vec::new();
    let mut primitive = Vec::new();
    let mut groups: BTreeMap<InvocationKey, Vec<&EmittedVertex>> = BTreeMap::new();
    for vertex in &stream.vertex {
        if vertex.key.instance != instance {
            continue;
        }
        groups.entry(vertex.key).or_default().push(vertex);
    }
    for emits in groups.values_mut() {
        emits.sort_by_key(|vertex| vertex.ordinal);
    }
    for emits in groups.values() {
        let mut run: Vec<u32> = Vec::new();
        let flush = |run: &mut Vec<u32>, primitive: &mut Vec<Primitive>| {
            for corners in expand_run(output.mode.output, run) {
                primitive.push(Primitive {
                    kind: match corners.len() {
                        1 => PrimitiveKind::Point,
                        2 => PrimitiveKind::Line,
                        _ => PrimitiveKind::Triangle,
                    },
                    vertex: corners,
                });
            }
            run.clear();
        };
        for emit in emits {
            if emit.cut {
                flush(&mut run, &mut primitive);
                continue;
            }
            let index = if let Some(existing) = remap.get(&emit.record) {
                *existing
            } else {
                let index = rows.len() as u32;
                rows.push(emit.values.clone());
                remap.insert(emit.record, index);
                index
            };
            run.push(index);
        }
        flush(&mut run, &mut primitive);
    }
    let vertex_output = godray_shader::vsout::VertexOutput {
        stride: output.stride,
        slot: output.slot.clone(),
        spec_id: output.spec_id,
    };
    let position_index =
        crate::frame::vsgeom::position_column(&vertex_output).ok_or(Error::MissingPosition)?;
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
    for row in &rows {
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
    Ok((
        ExportMesh {
            position,
            normal,
            uv,
            primitive,
        },
        stream,
    ))
}
