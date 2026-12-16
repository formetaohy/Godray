use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_shader::vsout::VertexMapping;

use crate::file::Error;

pub const RESTART_U16: u32 = 0xffff;
pub const RESTART_U32: u32 = 0xffff_ffff;

pub const FORMAT_R16_UINT: u32 = 57;
pub const FORMAT_R32_UINT: u32 = 42;

#[derive(Clone, Debug, PartialEq)]
pub struct VertexSub {
    pub sub: u32,
    pub indexed: bool,
    pub vertex_count: u32,
    pub index_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
    pub max_index: u32,
    pub index: Vec<u32>,
}

impl VertexSub {
    pub fn vs_draw(&self) -> lampas_frame::vsgeom::VsDraw {
        lampas_frame::vsgeom::VsDraw {
            sub: self.sub,
            indexed: self.indexed,
            vertex_count: self.vertex_count,
            index_count: self.index_count,
            instance_count: self.instance_count,
            first_vertex: self.first_vertex,
            first_index: self.first_index,
            first_instance: self.first_instance,
            vertex_offset: match self.indexed {
                true => 0,
                false => self.vertex_offset,
            },
            index: self.index.clone(),
        }
    }
}

pub fn topology_kind(raw: u32) -> Result<u32, Error> {
    match raw {
        1 => Ok(lampas_frame::vsgeom::TOPOLOGY_POINT_LIST),
        2 => Ok(lampas_frame::vsgeom::TOPOLOGY_LINE_LIST),
        3 => Ok(lampas_frame::vsgeom::TOPOLOGY_LINE_STRIP),
        4 => Ok(lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_LIST),
        5 => Ok(lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_STRIP),
        6 => Ok(lampas_frame::vsgeom::TOPOLOGY_LINE_LIST_ADJACENCY),
        7 => Ok(lampas_frame::vsgeom::TOPOLOGY_LINE_STRIP_ADJACENCY),
        8 => Ok(lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_LIST_ADJACENCY),
        9 => Ok(lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_STRIP_ADJACENCY),
        33..=64 => Ok(lampas_frame::vsgeom::TOPOLOGY_PATCH_LIST),
        other => Err(Error::UnsupportedCapture(format!(
            "vertex export does not apply to primitive topology {other}"
        ))),
    }
}

pub fn patch_control_points(raw: u32) -> u32 {
    match raw {
        33..=64 => raw - 32,
        _ => 0,
    }
}

pub fn strip_topology(raw: u32) -> bool {
    matches!(raw, 3 | 5 | 7 | 9)
}

pub fn index_width(format: u32) -> Result<u64, Error> {
    match format {
        FORMAT_R16_UINT => Ok(2),
        FORMAT_R32_UINT => Ok(4),
        other => Err(Error::UnsupportedCapture(format!(
            "vertex export cannot read index format {other}"
        ))),
    }
}

pub fn restart_value(format: u32) -> u32 {
    match format {
        FORMAT_R16_UINT => RESTART_U16,
        _ => RESTART_U32,
    }
}

pub fn read_index(data: &[u8], byte: u64, width: u64) -> Option<u32> {
    let start = usize::try_from(byte).ok()?;
    let end = start.checked_add(width as usize)?;
    let bytes = data.get(start..end)?;
    Some(match width {
        2 => u32::from(u16::from_le_bytes(bytes.try_into().expect("two bytes"))),
        _ => u32::from_le_bytes(bytes.try_into().expect("four bytes")),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawDraw {
    pub vertex_count: u32,
    pub index_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}

#[allow(clippy::too_many_arguments)]
pub fn expand_subs(
    raw: Vec<RawDraw>,
    indexed: bool,
    index_buffer: Option<(ObjectId, u64, u32)>,
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    restart: bool,
) -> Result<Vec<VertexSub>, Error> {
    let mut subs = Vec::new();
    for (sub_index, draw) in raw.into_iter().enumerate() {
        if draw.instance_count == 0
            || (indexed && draw.index_count == 0)
            || (!indexed && draw.vertex_count == 0)
        {
            continue;
        }
        let mut max_index = draw.vertex_count.saturating_sub(1);
        let mut stream = Vec::new();
        if indexed {
            let (buffer, index_offset, format) = index_buffer.ok_or_else(|| {
                Error::UnsupportedCapture(
                    "vertex export of an indexed draw without an index buffer".to_owned(),
                )
            })?;
            let data = contents.get(&buffer).ok_or(Error::MissingObject {
                kind: "buffer",
                id: buffer.raw(),
            })?;
            let width = index_width(format)?;
            let restart_cut = restart_value(format);
            let mut highest = 0u32;
            for position in 0..draw.index_count {
                let byte = index_offset.saturating_add(
                    u64::from(draw.first_index).saturating_add(u64::from(position)) * width,
                );
                let Some(value) = read_index(data, byte, width) else {
                    break;
                };
                if restart && value == restart_cut {
                    stream.push(u32::MAX);
                    continue;
                }
                highest = highest.max(value);
                stream.push(value);
            }
            max_index = highest;
        }
        subs.push(VertexSub {
            sub: sub_index as u32,
            indexed,
            vertex_count: draw.vertex_count,
            index_count: draw.index_count,
            instance_count: draw.instance_count,
            first_vertex: draw.first_vertex,
            first_index: draw.first_index,
            vertex_offset: draw.vertex_offset,
            first_instance: draw.first_instance,
            max_index,
            index: stream,
        });
    }
    Ok(subs)
}

pub fn mapping_of(subs: &[VertexSub]) -> Result<(VertexMapping, u64), Error> {
    if subs.is_empty() {
        return Err(Error::UnsupportedCapture(
            "vertex export found no draw to capture".to_owned(),
        ));
    }
    let mut low = u64::MAX;
    let mut high = 0u64;
    let mut first_instance = u32::MAX;
    let mut last_instance = 0u64;
    for sub in subs {
        let (span_low, span_high) = if sub.indexed {
            let end = u64::from(sub.max_index).saturating_add(1);
            (0u64, end)
        } else {
            let first = u64::from(sub.first_vertex);
            let end = first + u64::from(sub.max_index) + 1;
            (first, end)
        };
        low = low.min(span_low);
        high = high.max(span_high);
        first_instance = first_instance.min(sub.first_instance);
        last_instance =
            last_instance.max(u64::from(sub.first_instance) + u64::from(sub.instance_count.max(1)));
    }
    if high <= low || low == u64::MAX {
        return Err(Error::UnsupportedCapture(
            "vertex export found an empty vertex range".to_owned(),
        ));
    }
    let span = high - low;
    if span > u64::from(u32::MAX) {
        return Err(Error::UnsupportedCapture(
            "vertex export range exceeds four billion vertices".to_owned(),
        ));
    }
    let instance_span = last_instance
        .saturating_sub(u64::from(first_instance))
        .max(1);
    let total = span.saturating_mul(instance_span);
    if total > (1u64 << 31) {
        return Err(Error::UnsupportedCapture(
            "vertex export invocation count exceeds memory bounds".to_owned(),
        ));
    }
    Ok((
        VertexMapping {
            span: span as u32,
            vertex_base: low as u32,
            instance_base: first_instance,
        },
        total,
    ))
}

fn indirect_argument_size(argument: lampas_model::direct3d::IndirectArgument) -> u64 {
    use lampas_model::direct3d::IndirectArgument as Arg;
    match argument {
        Arg::Draw => 16,
        Arg::DrawIndexed => 20,
        Arg::Dispatch | Arg::DispatchMesh => 12,
        Arg::VertexBuffer { .. } | Arg::IndexBuffer => 16,
        Arg::Constant { count, .. } => u64::from(count) * 4,
        Arg::ConstantBufferView { .. } | Arg::ShaderResourceView { .. } => 8,
        Arg::UnorderedAccessView { .. } => 8,
        Arg::DispatchRays => 32,
        Arg::IncrementingConstant { .. } => 4,
    }
}

pub enum IndirectShape {
    None,
    Draw { argument_offset: u64 },
    DrawIndexed { argument_offset: u64 },
    Mixed,
}

pub fn indirect_shape(signature: &lampas_model::direct3d::CommandSignature) -> IndirectShape {
    use lampas_model::direct3d::IndirectArgument as Arg;
    let mut offset = 0u64;
    let mut shape = IndirectShape::None;
    for argument in &signature.arguments {
        let next = match argument {
            Arg::Draw => Some(IndirectShape::Draw {
                argument_offset: offset,
            }),
            Arg::DrawIndexed => Some(IndirectShape::DrawIndexed {
                argument_offset: offset,
            }),
            _ => None,
        };
        if let Some(next) = next {
            shape = match (&shape, &next) {
                (IndirectShape::None, _) => next,
                (
                    IndirectShape::Draw { argument_offset: a },
                    IndirectShape::Draw { argument_offset: b },
                ) if a == b => next,
                (
                    IndirectShape::DrawIndexed { argument_offset: a },
                    IndirectShape::DrawIndexed { argument_offset: b },
                ) if a == b => next,
                _ => IndirectShape::Mixed,
            };
        }
        offset += indirect_argument_size(*argument);
    }
    shape
}

pub fn read_u32_at(data: &[u8], byte: u64) -> Option<u32> {
    let start = usize::try_from(byte).ok()?;
    let bytes = data.get(start..start + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
}

pub fn expand_indirect_d3d12(
    data: &[u8],
    byte_stride: u32,
    argument_offset: u64,
    base_offset: u64,
    count: u32,
    indexed: bool,
) -> Vec<RawDraw> {
    let stride = u64::from(byte_stride.max(if indexed { 20 } else { 16 }));
    let fields = if indexed { 5u64 } else { 4u64 };
    let mut out = Vec::new();
    for sub in 0..count {
        let base = base_offset
            .saturating_add(u64::from(sub) * stride)
            .saturating_add(argument_offset);
        if base.saturating_add(fields * 4) > data.len() as u64 {
            break;
        }
        let read = |field: u64| read_u32_at(data, base + field * 4).unwrap_or(0);
        if indexed {
            out.push(RawDraw {
                vertex_count: 0,
                index_count: read(0),
                instance_count: read(1),
                first_vertex: 0,
                first_index: read(2),
                vertex_offset: read(3) as i32,
                first_instance: read(4),
            });
        } else {
            out.push(RawDraw {
                vertex_count: read(0),
                index_count: 0,
                instance_count: read(1),
                first_vertex: read(2),
                first_index: 0,
                vertex_offset: 0,
                first_instance: read(3),
            });
        }
    }
    out
}

pub fn expand_indirect_d3d11(data: &[u8], offset: u64, indexed: bool) -> Result<RawDraw, Error> {
    let size = if indexed { 20u64 } else { 16u64 };
    if offset.saturating_add(size) > data.len() as u64 {
        return Err(Error::UnsupportedCapture(
            "vertex export indirect arguments exceed the captured buffer".to_owned(),
        ));
    }
    let read = |field: u64| read_u32_at(data, offset + field * 4).unwrap_or(0);
    Ok(if indexed {
        RawDraw {
            vertex_count: 0,
            index_count: read(0),
            instance_count: read(1),
            first_vertex: 0,
            first_index: read(2),
            vertex_offset: read(3) as i32,
            first_instance: read(4),
        }
    } else {
        RawDraw {
            vertex_count: read(0),
            index_count: 0,
            instance_count: read(1),
            first_vertex: read(2),
            first_index: 0,
            vertex_offset: 0,
            first_instance: read(3),
        }
    })
}

pub fn buffer_bytes(capture_resources_size: u64, stride: u32, total: u64) -> Result<u64, Error> {
    let _ = capture_resources_size;
    total
        .checked_mul(u64::from(stride.max(1)))
        .ok_or_else(|| Error::UnsupportedCapture("vertex export size overflow".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::direct3d::{CommandSignature, IndirectArgument};

    #[test]
    fn topology_mapping_covers_d3d_values() {
        assert_eq!(
            topology_kind(1).unwrap(),
            lampas_frame::vsgeom::TOPOLOGY_POINT_LIST
        );
        assert_eq!(
            topology_kind(2).unwrap(),
            lampas_frame::vsgeom::TOPOLOGY_LINE_LIST
        );
        assert_eq!(
            topology_kind(3).unwrap(),
            lampas_frame::vsgeom::TOPOLOGY_LINE_STRIP
        );
        assert_eq!(
            topology_kind(4).unwrap(),
            lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_LIST
        );
        assert_eq!(
            topology_kind(5).unwrap(),
            lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_STRIP
        );
        assert_eq!(
            topology_kind(9).unwrap(),
            lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_STRIP_ADJACENCY
        );
        assert!(topology_kind(10).is_err());
        assert!(topology_kind(0).is_err());
        assert!(strip_topology(3));
        assert!(!strip_topology(4));
    }

    #[test]
    fn indirect_shape_layout_packs_arguments_in_order() {
        let signature = CommandSignature {
            root_signature: None,
            byte_stride: 64,
            node_mask: 0,
            arguments: vec![
                IndirectArgument::Constant {
                    root_parameter: 0,
                    destination_offset: 0,
                    count: 4,
                },
                IndirectArgument::DrawIndexed,
            ],
        };
        match indirect_shape(&signature) {
            IndirectShape::DrawIndexed { argument_offset } => assert_eq!(argument_offset, 16),
            _ => panic!("expected indexed draw shape"),
        }
        let plain = CommandSignature {
            root_signature: None,
            byte_stride: 16,
            node_mask: 0,
            arguments: vec![IndirectArgument::Draw],
        };
        match indirect_shape(&plain) {
            IndirectShape::Draw { argument_offset } => assert_eq!(argument_offset, 0),
            _ => panic!("expected draw shape"),
        }
    }

    #[test]
    fn indirect_d3d12_expands_indexed_arguments() {
        let mut data = Vec::new();
        for fields in [[3u32, 2, 10, 4, 5], [7, 1, 0, 0, 0]] {
            for value in fields {
                data.extend_from_slice(&value.to_le_bytes());
            }
        }
        let draws = expand_indirect_d3d12(&data, 20, 0, 0, 2, true);
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[0].index_count, 3);
        assert_eq!(draws[0].instance_count, 2);
        assert_eq!(draws[0].first_index, 10);
        assert_eq!(draws[0].vertex_offset, 4);
        assert_eq!(draws[0].first_instance, 5);
        assert_eq!(draws[1].index_count, 7);
    }

    #[test]
    fn indirect_d3d11_expands_vertex_arguments() {
        let mut data = Vec::new();
        for value in [6u32, 2, 11, 3] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        let draw = expand_indirect_d3d11(&data, 0, false).expect("draw");
        assert_eq!(draw.vertex_count, 6);
        assert_eq!(draw.instance_count, 2);
        assert_eq!(draw.first_vertex, 11);
        assert_eq!(draw.first_instance, 3);
        assert!(expand_indirect_d3d11(&data[..8], 0, false).is_err());
    }

    #[test]
    fn expand_subs_decodes_index_stream_with_restart() {
        let mut indices = Vec::new();
        for value in [1u16, 2, 0xffff, 3, 4] {
            indices.extend_from_slice(&value.to_le_bytes());
        }
        let buffer = ObjectId::from_raw(9);
        let mut contents = BTreeMap::new();
        contents.insert(buffer, indices);
        let subs = expand_subs(
            vec![RawDraw {
                vertex_count: 0,
                index_count: 5,
                instance_count: 1,
                first_vertex: 0,
                first_index: 0,
                vertex_offset: 7,
                first_instance: 0,
            }],
            true,
            Some((buffer, 0, FORMAT_R16_UINT)),
            &contents,
            true,
        )
        .expect("subs");
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].index, vec![1, 2, u32::MAX, 3, 4]);
        assert_eq!(subs[0].max_index, 4);
        let draw = subs[0].vs_draw();
        assert_eq!(draw.vertex_offset, 0);
    }

    #[test]
    fn mapping_spans_indexed_raw_index_space() {
        let subs = vec![
            VertexSub {
                sub: 0,
                indexed: true,
                vertex_count: 0,
                index_count: 3,
                instance_count: 2,
                first_vertex: 0,
                first_index: 0,
                vertex_offset: 0,
                first_instance: 4,
                max_index: 11,
                index: vec![9, 10, 11],
            },
            VertexSub {
                sub: 1,
                indexed: false,
                vertex_count: 5,
                index_count: 0,
                instance_count: 1,
                first_vertex: 20,
                first_index: 0,
                vertex_offset: 0,
                first_instance: 4,
                max_index: 4,
                index: Vec::new(),
            },
        ];
        let (mapping, total) = mapping_of(&subs).expect("mapping");
        assert_eq!(mapping.vertex_base, 0);
        assert_eq!(mapping.span, 25);
        assert_eq!(mapping.instance_base, 4);
        assert_eq!(total, 25 * 2);
    }
}
