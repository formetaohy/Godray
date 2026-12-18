use std::collections::BTreeMap;
use std::path::Path;

use crate::geometry::{Attribute, Binding, IndexBinding, IndexFormat, Input, Selection};
use lampas_core::ObjectId;
use lampas_frame::geometry::Error as GeometryError;
use lampas_frame::{Capture, DrawCall, EventKind, Frame};
use lampas_model::ContentStage;
use lampas_model::vulkan::{DynamicKind, DynamicState, Object};
use lampas_replay::{Boundary, BufferRange, Options};

use crate::adapter::Error;
use crate::adapter::format::{quote, short};

#[derive(Clone, Copy)]
struct Draw {
    vertex_count: u32,
    index_count: u32,
    instance_count: u32,
    first_vertex: u32,
    first_index: u32,
    vertex_offset: i32,
    first_instance: u32,
    sub: u32,
}

impl Draw {
    fn parameters(self) -> crate::DrawParameters {
        crate::DrawParameters {
            sub: self.sub,
            vertex_count: self.vertex_count,
            index_count: self.index_count,
            instance_count: self.instance_count,
            first_vertex: self.first_vertex,
            first_index: self.first_index,
            vertex_offset: self.vertex_offset,
            first_instance: self.first_instance,
        }
    }
}

#[derive(Clone, Copy)]
struct IndirectPlan {
    buffer: ObjectId,
    offset: u64,
    stride: u64,
    count: u32,
    count_buffer: Option<(ObjectId, u64)>,
    indexed: bool,
}

struct ByteCountPlan {
    counter: ObjectId,
    counter_offset: u64,
    counter_value_offset: u32,
    vertex_stride: u32,
    instance_count: u32,
    first_instance: u32,
}

enum Sequence {
    Direct(Draw),
    Multi(Vec<Draw>),
    Indirect(IndirectPlan),
    ByteCount(ByteCountPlan),
}

struct Plan {
    event: u32,
    label: String,
    sequence: Sequence,
    index: Option<IndexBinding>,
    bindings: Vec<Binding>,
    attributes: Vec<Attribute>,
    indexed: bool,
    restart: Option<u32>,
    ranges: Vec<BufferRange>,
}

fn attribute_plan(
    attribute: &lampas_model::vulkan::VertexAttribute,
) -> Result<Attribute, GeometryError> {
    let unsupported = || GeometryError::UnsupportedVertexFormat {
        location: attribute.location,
        format: attribute.format,
    };
    let format =
        lampas_image::PixelFormat::from_vulkan_raw(attribute.format).ok_or_else(unsupported)?;
    format
        .aspect_channels(lampas_image::ImageAspect::Color)
        .ok_or_else(unsupported)?;
    Ok(Attribute {
        location: attribute.location,
        binding: attribute.binding,
        offset: u64::from(attribute.offset),
        format,
    })
}

impl Plan {
    fn of(capture: &Capture, frame: &Frame, event: u32) -> Result<Self, GeometryError> {
        let entry = frame
            .events
            .iter()
            .find(|candidate| candidate.id.raw() == event)
            .ok_or(GeometryError::MissingEvent(event))?;
        if entry.kind != EventKind::Draw {
            return Err(GeometryError::NotDraw {
                event,
                kind: entry.kind.name(),
            });
        }
        let call = entry
            .draw
            .clone()
            .ok_or(GeometryError::MissingDraw { event })?;
        let state = entry
            .state
            .as_ref()
            .ok_or(GeometryError::MissingState { event })?;
        let pipeline = match entry.pipeline {
            Some(pipeline_id) => {
                let Some(Object::GraphicsPipeline(pipeline)) =
                    capture.objects.get(pipeline_id).map(|entry| &entry.object)
                else {
                    return Err(GeometryError::MissingPipelineObject {
                        pipeline: pipeline_id,
                    });
                };
                Some(pipeline)
            }
            None => {
                if state.shader_objects.is_empty() {
                    return Err(GeometryError::MissingPipeline { event });
                }
                None
            }
        };
        let dynamic = state.dynamic.iter().rev().find_map(|state| match state {
            DynamicState::VertexInput {
                bindings,
                attributes,
            } => Some((bindings.as_slice(), attributes.as_slice())),
            _ => None,
        });
        let (bindings, attributes): (
            &[lampas_model::vulkan::VertexBinding],
            &[lampas_model::vulkan::VertexAttribute],
        ) = match (dynamic, pipeline) {
            (Some((bindings, attributes)), _) => (bindings, attributes),
            (None, Some(pipeline)) => (
                pipeline.vertex_bindings.as_slice(),
                pipeline.vertex_attributes.as_slice(),
            ),
            (None, None) => (&[], &[]),
        };
        let attributes = attributes
            .iter()
            .map(attribute_plan)
            .collect::<Result<Vec<_>, GeometryError>>()?;
        let mut plans = Vec::new();
        for binding in bindings {
            if !attributes
                .iter()
                .any(|attribute| attribute.binding == binding.binding)
            {
                continue;
            }
            let Some(vertex) = state
                .vertex_buffers
                .iter()
                .find(|candidate| candidate.binding == binding.binding)
            else {
                return Err(GeometryError::MissingVertexBinding {
                    location: attributes
                        .iter()
                        .find(|attribute| attribute.binding == binding.binding)
                        .map(|attribute| attribute.location)
                        .unwrap_or(0),
                    binding: binding.binding,
                });
            };
            if vertex.buffer.is_none() {
                return Err(GeometryError::MissingVertexBinding {
                    location: attributes
                        .iter()
                        .find(|attribute| attribute.binding == binding.binding)
                        .map(|attribute| attribute.location)
                        .unwrap_or(0),
                    binding: binding.binding,
                });
            }
            plans.push(Binding {
                binding: binding.binding,
                buffer: vertex.buffer,
                offset: vertex.offset,
                stride: vertex.stride.unwrap_or(u64::from(binding.stride)),
                per_instance: binding.input_rate == 1,
                divisor: binding.divisor.max(1),
            });
        }
        let mut ranges: Vec<BufferRange> = Vec::new();
        let mut note = |buffer: ObjectId| -> Result<(), GeometryError> {
            if ranges.iter().any(|range| range.buffer == buffer) {
                return Ok(());
            }
            let Some(Object::Buffer(object)) =
                capture.objects.get(buffer).map(|entry| &entry.object)
            else {
                return Err(GeometryError::MissingBuffer { buffer });
            };
            ranges.push(BufferRange {
                buffer,
                offset: 0,
                size: object.size,
            });
            Ok(())
        };
        for binding in &plans {
            note(binding.buffer)?;
        }
        let restart_enable = match pipeline {
            Some(pipeline) => {
                match state.dynamic_gated(pipeline, DynamicKind::PrimitiveRestartEnable) {
                    Some(DynamicState::PrimitiveRestartEnable(enable)) => *enable,
                    _ => pipeline.primitive_restart,
                }
            }
            None => match state.dynamic(DynamicKind::PrimitiveRestartEnable) {
                Some(DynamicState::PrimitiveRestartEnable(enable)) => *enable,
                _ => false,
            },
        };
        let mut index_restart = None;
        let index = match (&call, &state.index_buffer) {
            (
                DrawCall::Indexed { .. }
                | DrawCall::Indirect { indexed: true, .. }
                | DrawCall::IndirectCount { indexed: true, .. }
                | DrawCall::Multi { indexed: true, .. },
                Some(binding),
            ) => {
                let (format, restart) = match binding.index_type {
                    0 => (IndexFormat::U16, 0xffffu32),
                    1 => (IndexFormat::U32, 0xffff_ffff),
                    1_000_264_000 => (IndexFormat::U8, 0xff),
                    kind => {
                        return Err(GeometryError::UnsupportedIndexType { event, kind });
                    }
                };
                let restart = match state.dynamic(DynamicKind::PrimitiveRestartIndex) {
                    Some(DynamicState::PrimitiveRestartIndex(value)) => *value,
                    _ => restart,
                };
                note(binding.buffer)?;
                index_restart = restart_enable.then_some(restart);
                Some(IndexBinding {
                    buffer: binding.buffer,
                    offset: binding.offset,
                    format,
                })
            }
            _ => None,
        };
        let (sequence, indexed) = match call {
            DrawCall::Vertices {
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
            } => (
                Sequence::Direct(Draw {
                    vertex_count,
                    index_count: 0,
                    instance_count,
                    first_vertex,
                    first_index: 0,
                    vertex_offset: 0,
                    first_instance,
                    sub: 0,
                }),
                false,
            ),
            DrawCall::Indexed {
                index_count,
                instance_count,
                first_index,
                vertex_offset,
                first_instance,
            } => (
                Sequence::Direct(Draw {
                    vertex_count: 0,
                    index_count,
                    instance_count,
                    first_vertex: 0,
                    first_index,
                    vertex_offset,
                    first_instance,
                    sub: 0,
                }),
                true,
            ),
            DrawCall::Indirect {
                buffer,
                offset,
                draw_count,
                stride,
                indexed,
            } => {
                note(buffer)?;
                (
                    Sequence::Indirect(IndirectPlan {
                        buffer,
                        offset,
                        stride: u64::from(stride),
                        count: draw_count,
                        count_buffer: None,
                        indexed,
                    }),
                    indexed,
                )
            }
            DrawCall::IndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                indexed,
            } => {
                note(buffer)?;
                note(count_buffer)?;
                (
                    Sequence::Indirect(IndirectPlan {
                        buffer,
                        offset,
                        stride: u64::from(stride),
                        count: max_draw_count,
                        count_buffer: Some((count_buffer, count_offset)),
                        indexed,
                    }),
                    indexed,
                )
            }
            DrawCall::Multi {
                segments,
                instances,
                first_instance,
                indexed,
            } => {
                let draws = segments
                    .iter()
                    .enumerate()
                    .map(|(sub, segment)| Draw {
                        vertex_count: match indexed {
                            true => 0,
                            false => segment.count,
                        },
                        index_count: match indexed {
                            true => segment.count,
                            false => 0,
                        },
                        instance_count: instances,
                        first_vertex: match indexed {
                            true => 0,
                            false => segment.first,
                        },
                        first_index: match indexed {
                            true => segment.first,
                            false => 0,
                        },
                        vertex_offset: segment.vertex_offset,
                        first_instance,
                        sub: sub as u32,
                    })
                    .collect();
                (Sequence::Multi(draws), indexed)
            }
            DrawCall::MeshTasks { .. } | DrawCall::MeshTasksNv { .. } => {
                return Err(GeometryError::UnsupportedDraw("mesh tasks"));
            }
            DrawCall::MeshTasksIndirect { .. } | DrawCall::MeshTasksIndirectCount { .. } => {
                return Err(GeometryError::UnsupportedDraw("mesh task indirection"));
            }
            DrawCall::Bytes {
                instance_count,
                first_instance,
                counter,
                counter_offset,
                counter_value_offset,
                vertex_stride,
            } => {
                note(counter)?;
                (
                    Sequence::ByteCount(ByteCountPlan {
                        counter,
                        counter_offset,
                        counter_value_offset,
                        vertex_stride,
                        instance_count,
                        first_instance,
                    }),
                    false,
                )
            }
            DrawCall::Generated { .. } => {
                return Err(GeometryError::UnsupportedGenerated { event });
            }
            DrawCall::Cluster { .. } | DrawCall::ClusterIndirect { .. } => {
                return Err(GeometryError::UnsupportedDraw("cluster culling"));
            }
        };
        if indexed && index.is_none() {
            return Err(GeometryError::UnsupportedDraw(
                "an indexed draw without an index buffer",
            ));
        }
        Ok(Self {
            event,
            label: entry.label.clone(),
            sequence,
            index,
            bindings: plans,
            attributes,
            indexed,
            restart: index_restart,
            ranges,
        })
    }

    fn ranges(&self) -> &[BufferRange] {
        &self.ranges
    }

    fn draws(&self, contents: &BTreeMap<ObjectId, Vec<u8>>) -> Result<Vec<Draw>, GeometryError> {
        let buffer = |id: ObjectId| -> Result<&[u8], GeometryError> {
            contents
                .get(&id)
                .map(Vec::as_slice)
                .ok_or(GeometryError::MissingBufferContent { buffer: id })
        };
        match &self.sequence {
            Sequence::Direct(draw) => Ok(vec![*draw]),
            Sequence::Multi(draws) => Ok(draws.clone()),
            Sequence::Indirect(indirect) => {
                let count = self.indirect_count(buffer, *indirect)?;
                let data = buffer(indirect.buffer)?;
                (0..count)
                    .map(|sub| self.indirect_draw(data, *indirect, sub, count))
                    .collect()
            }
            Sequence::ByteCount(plan) => {
                let data = buffer(plan.counter)?;
                let start = usize::try_from(plan.counter_offset).map_err(|_| {
                    GeometryError::InvalidByteCount {
                        event: self.event,
                        value: 0,
                        offset: plan.counter_value_offset,
                        stride: plan.vertex_stride,
                    }
                })?;
                let end = start
                    .checked_add(4)
                    .ok_or(GeometryError::InvalidByteCount {
                        event: self.event,
                        value: 0,
                        offset: plan.counter_value_offset,
                        stride: plan.vertex_stride,
                    })?;
                let Some(bytes) = data.get(start..end) else {
                    return Err(GeometryError::ByteCountOverrun {
                        event: self.event,
                        offset: plan.counter_offset,
                        size: data.len() as u64,
                    });
                };
                let value = u32::from_le_bytes(bytes.try_into().expect("four counter bytes"));
                let subtractable = value.checked_sub(plan.counter_value_offset);
                let vertex_stride = plan.vertex_stride;
                let (Some(difference), true) = (subtractable, vertex_stride != 0) else {
                    return Err(GeometryError::InvalidByteCount {
                        event: self.event,
                        value,
                        offset: plan.counter_value_offset,
                        stride: plan.vertex_stride,
                    });
                };
                Ok(vec![Draw {
                    vertex_count: difference / vertex_stride,
                    index_count: 0,
                    instance_count: plan.instance_count,
                    first_vertex: 0,
                    first_index: 0,
                    vertex_offset: 0,
                    first_instance: plan.first_instance,
                    sub: 0,
                }])
            }
        }
    }

    fn indirect_count<'a>(
        &self,
        buffer: impl Fn(ObjectId) -> Result<&'a [u8], GeometryError>,
        indirect: IndirectPlan,
    ) -> Result<u32, GeometryError> {
        match indirect.count_buffer {
            Some((count_buffer, offset)) => {
                let data = buffer(count_buffer)?;
                let end = offset.checked_add(4).ok_or(GeometryError::IndirectCount {
                    event: self.event,
                    count: indirect.count,
                })?;
                if end > data.len() as u64 {
                    return Err(GeometryError::IndirectCount {
                        event: self.event,
                        count: indirect.count,
                    });
                }
                Ok(u32::from_le_bytes(
                    data[offset as usize..end as usize]
                        .try_into()
                        .expect("four bytes"),
                )
                .min(indirect.count))
            }
            None => Ok(indirect.count),
        }
    }

    fn indirect_draw(
        &self,
        data: &[u8],
        indirect: IndirectPlan,
        sub: u32,
        count: u32,
    ) -> Result<Draw, GeometryError> {
        let base = u64::from(sub)
            .checked_mul(indirect.stride)
            .and_then(|stride| indirect.offset.checked_add(stride))
            .ok_or(GeometryError::IndirectAddress {
                event: self.event,
                draw: sub,
                offset: indirect.offset,
                stride: indirect.stride,
            })?;
        let fields = if indirect.indexed { 5 } else { 4 };
        let end = base
            .checked_add(fields * 4)
            .ok_or(GeometryError::IndirectAddress {
                event: self.event,
                draw: sub,
                offset: indirect.offset,
                stride: indirect.stride,
            })?;
        if end > data.len() as u64 {
            return Err(GeometryError::SubDrawOutOfRange {
                event: self.event,
                count,
            });
        }
        let read = |offset: u64| -> u32 {
            let start = (base + offset) as usize;
            u32::from_le_bytes(data[start..start + 4].try_into().expect("four bytes"))
        };
        if indirect.indexed {
            Ok(Draw {
                vertex_count: 0,
                index_count: read(0),
                instance_count: read(4),
                first_vertex: 0,
                first_index: read(8),
                vertex_offset: read(12) as i32,
                first_instance: read(16),
                sub,
            })
        } else {
            Ok(Draw {
                vertex_count: read(0),
                index_count: 0,
                instance_count: read(4),
                first_vertex: read(8),
                first_index: 0,
                vertex_offset: 0,
                first_instance: read(12),
                sub,
            })
        }
    }

    fn input(
        &self,
        contents: &BTreeMap<ObjectId, Vec<u8>>,
    ) -> Result<(Input, Vec<crate::DrawParameters>), GeometryError> {
        let draws: Vec<Draw> = self.draws(contents)?;
        let parameters: Vec<crate::DrawParameters> =
            draws.into_iter().map(Draw::parameters).collect();
        let input = Input {
            event: self.event,
            label: self.label.clone(),
            indexed: self.indexed,
            indirect: matches!(&self.sequence, Sequence::Indirect(_)),
            draws: parameters.clone(),
            attributes: self.attributes.clone(),
            bindings: self.bindings.clone(),
            index: self.index,
            restart: self.restart,
            draw_states: BTreeMap::new(),
        };
        Ok((input, parameters))
    }
}

fn geometry_draw_text(geometry: &crate::geometry::Geometry) -> String {
    let draw = geometry.draw;
    let mut out = format!(
        "event {} draw {}\nsub={} of {} {} elements={} instances={} firstInstance={} firstElement={} vertexOffset={} instance={} shown={} skipped={}\n",
        geometry.event,
        quote(&geometry.label),
        draw.sub,
        geometry.draws,
        match geometry.indexed {
            true => "indices",
            false => "vertices",
        },
        draw.elements(),
        draw.instance_count,
        draw.first_instance,
        match geometry.indexed {
            true => draw.first_index,
            false => draw.first_vertex,
        },
        draw.vertex_offset,
        geometry.instance,
        geometry.rows.len(),
        geometry.skipped
    );
    for column in &geometry.columns {
        out.push_str(&format!(
            "column location={} binding={} format={} components={}\n",
            column.location, column.binding, column.format_name, column.components
        ));
    }
    out.push_str("index vertex");
    for column in &geometry.columns {
        out.push_str(&format!(" a{}", column.location));
    }
    out.push('\n');
    for row in &geometry.rows {
        out.push_str(&match row.index {
            Some(index) => index.to_string(),
            None => "-".to_owned(),
        });
        out.push(' ');
        if row.restart {
            out.push_str("restart");
        } else {
            out.push_str(
                &row.vertex
                    .map(|vertex| vertex.to_string())
                    .unwrap_or_else(|| "-".to_owned()),
            );
        }
        for (column, values) in geometry.columns.iter().zip(row.values.iter()) {
            out.push(' ');
            let shown = usize::from(column.components).max(1);
            let parts: Vec<String> = values[..shown.min(values.len())]
                .iter()
                .map(|value| short(*value))
                .collect();
            out.push_str(&parts.join(","));
        }
        out.push('\n');
    }
    out
}

fn draw_list_text(
    event: u32,
    label: &str,
    indexed: bool,
    indirect: bool,
    draws: &[crate::DrawParameters],
) -> String {
    let mut out = format!(
        "event {event} draw {} ({})\n",
        quote(label),
        match indirect {
            true => "indirect",
            false => "direct",
        }
    );
    out.push_str(&format!(
        "draws={} indexed={} columns: sub vertexCount indexCount instanceCount firstVertex firstIndex vertexOffset firstInstance instances\n",
        draws.len(),
        indexed
    ));
    for draw in draws {
        out.push_str(&format!(
            "{} {} {} {} {} {} {} {} {}\n",
            draw.sub,
            draw.vertex_count,
            draw.index_count,
            draw.instance_count,
            draw.first_vertex,
            draw.first_index,
            draw.vertex_offset,
            draw.first_instance,
            match draw.instance_count {
                0 => "none".to_owned(),
                count => format!(
                    "{}..{}",
                    draw.first_instance,
                    draw.first_instance.saturating_add(count)
                ),
            }
        ));
    }
    out
}

fn mesh_indirect_contents(
    capture: &Capture,
    frame: &Frame,
    event: u32,
) -> BTreeMap<ObjectId, Vec<u8>> {
    let mut contents = BTreeMap::new();
    let Some(entry) = frame
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
    else {
        return contents;
    };
    let mut buffers = Vec::new();
    match entry.draw.clone() {
        Some(DrawCall::MeshTasksIndirect { buffer, .. }) => buffers.push(buffer),
        Some(DrawCall::MeshTasksIndirectCount {
            buffer,
            count_buffer,
            ..
        }) => {
            buffers.push(buffer);
            buffers.push(count_buffer);
        }
        _ => {}
    }
    for buffer in buffers {
        if let Some(content) = capture.resource_content(frame.frame, buffer)
            && let Some(snapshot) = content.start.as_ref()
            && let lampas_model::vulkan::Content::Buffer { data, .. } = &snapshot.content
        {
            contents.insert(buffer, data.clone());
        }
    }
    contents
}

fn mesh_indirect_patch(
    capture: &Capture,
    frame: &Frame,
    event: u32,
    sub: u32,
) -> Result<Option<lampas_replay::mesh::MeshPatch>, Error> {
    let Some(entry) = frame
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
    else {
        return Ok(None);
    };
    let Some(call) = entry.draw.clone() else {
        return Ok(None);
    };
    let (buffer, offset, stride, count_target) = match call {
        DrawCall::MeshTasksIndirect {
            buffer,
            offset,
            stride,
            ..
        } => (buffer, offset, stride, None),
        DrawCall::MeshTasksIndirectCount {
            buffer,
            offset,
            stride,
            count_buffer,
            count_offset,
            ..
        } => (buffer, offset, stride, Some((count_buffer, count_offset))),
        _ => return Ok(None),
    };
    let content = capture
        .resource_content(frame.frame, buffer)
        .and_then(|content| content.start.as_ref())
        .and_then(|snapshot| match &snapshot.content {
            lampas_model::vulkan::Content::Buffer { data, .. } => Some(data.clone()),
            _ => None,
        });
    let mut writes = Vec::new();
    if let Some(data) = content
        && let Some(base) = offset
            .checked_add(u64::from(sub) * u64::from(stride.max(12)))
            .and_then(|base| {
                base.checked_add(12)
                    .filter(|end| *end <= data.len() as u64)
                    .map(|_| base)
            })
    {
        writes.push(lampas_replay::mesh::MeshPatchWrite {
            buffer,
            offset,
            bytes: data[base as usize..base as usize + 12].to_vec(),
        });
    }
    if let Some((count_buffer, count_offset)) = count_target {
        writes.push(lampas_replay::mesh::MeshPatchWrite {
            buffer: count_buffer,
            offset: count_offset,
            bytes: 1u32.to_le_bytes().to_vec(),
        });
    }
    if writes.is_empty() {
        return Ok(None);
    }
    Ok(Some(lampas_replay::mesh::MeshPatch { writes }))
}

fn mesh_geometry_output(geometry: &lampas_frame::meshgeom::MeshGeometry) -> String {
    let mut out = format!(
        "event {} meshlets={}\n",
        geometry.event,
        geometry.meshlets.len()
    );
    for column in &geometry.vertex_columns {
        out.push_str(&format!(
            "vertexColumn name={} location={} builtin={} components={}\n",
            quote(&column.name),
            column
                .location
                .map(|location| location.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            column.built_in.clone().unwrap_or_else(|| "-".to_owned()),
            column.components
        ));
    }
    for column in &geometry.primitive_columns {
        out.push_str(&format!(
            "primitiveColumn name={} location={} builtin={} components={}\n",
            quote(&column.name),
            column
                .location
                .map(|location| location.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            column.built_in.clone().unwrap_or_else(|| "-".to_owned()),
            column.components
        ));
    }
    for meshlet in &geometry.meshlets {
        out.push_str(&format!(
            "meshlet {} vertices={} primitives={}\n",
            meshlet.meshlet, meshlet.vertex_count, meshlet.primitive_count
        ));
        out.push_str("vertex");
        for column in &geometry.vertex_columns {
            out.push_str(&format!(" {}", column.name));
        }
        out.push('\n');
        for vertex in &meshlet.vertices {
            out.push_str(&vertex.vertex.to_string());
            for (column, values) in geometry.vertex_columns.iter().zip(vertex.values.iter()) {
                out.push(' ');
                let shown = usize::from(column.components).max(1);
                let parts: Vec<String> = values[..shown.min(values.len())]
                    .iter()
                    .map(|value| short(*value))
                    .collect();
                out.push_str(&parts.join(","));
            }
            out.push('\n');
        }
        out.push_str("primitive indices");
        for column in &geometry.primitive_columns {
            out.push_str(&format!(" {}", column.name));
        }
        out.push('\n');
        for primitive in &meshlet.primitives {
            out.push_str(&primitive.primitive.to_string());
            out.push(' ');
            out.push_str(
                &primitive
                    .indices
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            );
            for (column, values) in geometry
                .primitive_columns
                .iter()
                .zip(primitive.values.iter())
            {
                out.push(' ');
                let shown = usize::from(column.components).max(1);
                let parts: Vec<String> = values[..shown.min(values.len())]
                    .iter()
                    .map(|value| short(*value))
                    .collect();
                out.push_str(&parts.join(","));
            }
            if primitive.culled {
                out.push_str(" culled");
            }
            out.push('\n');
        }
    }
    out
}

fn mesh_geometry_text(
    data: &mut Capture,
    path: &Path,
    model: &Frame,
    event: u32,
    index: u32,
    validate: bool,
    sub: Option<u32>,
) -> Result<Option<lampas_replay::ProbeResult<String>>, Error> {
    let Ok(shape) = lampas_frame::meshgeom::MeshShape::of(data, model, event) else {
        return Ok(None);
    };
    data.attach_content(path, |frame_id, _, stage| {
        frame_id == index && stage == ContentStage::Start
    })?;
    let contents = mesh_indirect_contents(data, model, event);
    let draws = lampas_replay::mesh::mesh_draws(data, index, event, &contents)?;
    let chosen = sub.unwrap_or(0);
    if chosen as usize >= draws.len() {
        return Err(lampas_frame::meshgeom::Error::SubDrawOutOfRange {
            event,
            count: draws.len() as u32,
        }
        .into());
    }
    let mesh_draw = &draws[chosen as usize];
    let slots = mesh_draw.meshlets();
    let patch = mesh_indirect_patch(data, model, event, chosen)?;
    let entry = model
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
        .ok_or_else(|| Error::MissingEvent {
            path: path.to_path_buf(),
            event,
        })?;
    let _ = shape;
    let extraction = lampas_replay::mesh::extract(
        data,
        event,
        entry.depth,
        index,
        validate,
        slots,
        patch.as_ref(),
    )?;
    let mesh_output = extraction
        .mesh_output
        .as_ref()
        .ok_or(lampas_frame::meshgeom::Error::NotMesh(event))?;
    let mut geometry =
        lampas_frame::meshgeom::decode_mesh(mesh_output, &extraction.bytes, extraction.meshlets)?;
    geometry.event = event;
    Ok(Some(lampas_replay::ProbeResult {
        value: mesh_geometry_output(&geometry),
        validation: extraction.validation,
    }))
}

fn export_obj_text(
    capture: &mut Capture,
    path: &Path,
    frame: &Frame,
    frame_index: u32,
    event: u32,
    validate: bool,
    instance: u32,
    sub: Option<u32>,
    out: &Path,
    cage: bool,
    force: bool,
) -> Result<lampas_replay::ProbeResult<String>, Error> {
    use std::fmt::Write as _;
    capture.attach_content(path, |frame_id, _, stage| {
        frame_id == frame_index && stage == ContentStage::Start
    })?;
    let entry = frame
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
        .ok_or_else(|| Error::MissingEvent {
            path: path.to_path_buf(),
            event,
        })?;
    let depth = entry.depth;
    let mesh_pipeline = lampas_frame::meshgeom::MeshShape::of(capture, frame, event).is_ok();
    let tessellation_pipeline = lampas_replay::posttes::event_has_tessellation(capture, entry);
    let geometry_pipeline = lampas_replay::postgs::event_has_geometry(capture, entry);
    let (export, note, validation) = if cage {
        let extraction =
            lampas_replay::cage::extract_cage(capture, event, depth, frame_index, validate)?;
        let export = lampas_frame::vsgeom::decode_export_cage(
            extraction.output.stride,
            &extraction.output.slot,
            &extraction.bytes,
            extraction.patches,
            extraction.output.output_vertices,
        )
        .map_err(|error| Error::UnsupportedQuery(format!("control cage export: {error}")))?;
        (
            export,
            format!(
                "patches={} controlPoints={} instances={}",
                extraction.patches, extraction.output.output_vertices, extraction.instances
            ),
            extraction.validation,
        )
    } else if mesh_pipeline {
        let contents = mesh_indirect_contents(capture, frame, event);
        let draws = lampas_replay::mesh::mesh_draws(capture, frame_index, event, &contents)?;
        let chosen = sub.unwrap_or(0);
        if chosen as usize >= draws.len() {
            return Err(lampas_frame::meshgeom::Error::SubDrawOutOfRange {
                event,
                count: draws.len() as u32,
            }
            .into());
        }
        let mesh_draw = &draws[chosen as usize];
        let slots = mesh_draw.meshlets();
        let patch = mesh_indirect_patch(capture, frame, event, chosen)?;
        let extraction = lampas_replay::mesh::extract(
            capture,
            event,
            depth,
            frame_index,
            validate,
            slots,
            patch.as_ref(),
        )?;
        let mesh_output = extraction
            .mesh_output
            .as_ref()
            .ok_or(lampas_frame::meshgeom::Error::NotMesh(event))?;
        let mut geometry = lampas_frame::meshgeom::decode_mesh(
            mesh_output,
            &extraction.bytes,
            extraction.meshlets,
        )?;
        geometry.event = event;
        let export = lampas_frame::meshgeom::decode_export_mesh(&geometry).ok_or_else(|| {
            Error::UnsupportedQuery(
                "the mesh shader exposes no position output to export".to_owned(),
            )
        })?;
        (
            export,
            format!("meshlets={} sub={chosen}", extraction.meshlets),
            extraction.validation,
        )
    } else if geometry_pipeline {
        let extraction =
            lampas_replay::postgs::extract_geometry(capture, event, depth, frame_index, validate)?;
        let (export, stream) = lampas_frame::gsgeom::decode_export_geometry(
            &extraction.output,
            &extraction.bytes,
            instance,
        )
        .map_err(|error| Error::UnsupportedQuery(format!("geometry export: {error}")))?;
        (
            export,
            format!(
                "invocations={} emits={} instance={instance}",
                extraction.invocations, stream.records
            ),
            extraction.validation,
        )
    } else if tessellation_pipeline {
        let extraction = lampas_replay::posttes::extract_tessellation(
            capture,
            event,
            depth,
            frame_index,
            validate,
        )?;
        let input = lampas_frame::tessgeom::TessDecodeInput {
            output: &extraction.output,
            control: &extraction.control,
            control_bytes: &extraction.control_bytes,
            bytes: &extraction.bytes,
            vertex_base: extraction.vertex_base,
            patches: extraction.patches,
            instance,
            instances: extraction.instances,
            mode: extraction.mode,
        };
        let geometry = lampas_frame::tessgeom::decode_tessellation(&input)
            .map_err(|error| Error::UnsupportedQuery(format!("tessellation export: {error}")))?;
        let matched = geometry.matched;
        let orphans = geometry.orphans;
        let export = lampas_frame::tessgeom::export_mesh(&geometry, &extraction.output)
            .map_err(|error| Error::UnsupportedQuery(format!("tessellation export: {error}")))?;
        (
            export,
            format!(
                "patches={} matched={} unmatchedLattice={orphans}",
                extraction.patches, matched
            ),
            extraction.validation,
        )
    } else {
        let extraction =
            lampas_replay::postvs::extract_vertex(capture, event, depth, frame_index, validate)?;
        let restart = extraction.restart.is_some();
        let export = lampas_frame::vsgeom::decode_export_mesh(
            &extraction.output,
            &extraction.bytes,
            &extraction.mapping,
            extraction.topology,
            restart,
            &extraction.draws,
            instance,
            extraction.patch_control_points,
        )
        .map_err(|error| Error::UnsupportedQuery(format!("vertex export: {error}")))?;
        (
            export,
            format!("draws={} instance={instance}", extraction.draws.len()),
            extraction.validation,
        )
    };
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} {}",
        out.display(),
        crate::adapter::format::bytes(text_obj.len() as u64),
        export.position.len(),
        export.primitive.len(),
        note
    );
    Ok(lampas_replay::ProbeResult {
        value: text,
        validation,
    })
}

pub fn geometry_text(
    capture: &mut Capture,
    path: &Path,
    frame: &Frame,
    frame_index: u32,
    event: u32,
    validate: bool,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
    out: Option<&Path>,
    cage: bool,
    force: bool,
) -> Result<lampas_replay::ProbeResult<String>, Error> {
    if !frame
        .events
        .iter()
        .any(|candidate| candidate.id.raw() == event)
    {
        return Err(Error::MissingEvent {
            path: path.to_path_buf(),
            event,
        });
    }
    if cage && out.is_none() {
        return Err(Error::UnsupportedQuery(
            "control cage inspection requires --out; pass an OBJ export destination".to_owned(),
        ));
    }
    if let Some(out) = out {
        return export_obj_text(
            capture,
            path,
            frame,
            frame_index,
            event,
            validate,
            instance,
            sub,
            out,
            cage,
            force,
        );
    }
    if let Some(result) =
        mesh_geometry_text(capture, path, frame, event, frame_index, validate, sub)?
    {
        return Ok(result);
    }
    let plan = Plan::of(capture, frame, event)?;
    capture.attach_content(path, |frame_id, _, stage| {
        frame_id == frame_index && stage == ContentStage::Start
    })?;
    let entry = frame
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
        .expect("geometry event checked present");
    let probe = lampas_replay::read_buffers(
        capture,
        &Options {
            compare: false,
            validate,
            profile: false,
            boundary: Some(Boundary {
                event,
                depth: entry.depth,
                resource: None,
                probe: None,
            }),
            target: None,
            frame: Some(frame_index),
            variant: None,
            overrides: Default::default(),
        },
        plan.ranges(),
    )?;
    let contents: BTreeMap<ObjectId, Vec<u8>> = probe
        .value
        .into_iter()
        .map(|read| (read.buffer, read.data))
        .collect();
    let (input, list) = plan.input(&contents)?;
    let mut text = String::new();
    match sub {
        Some(sub) => {
            let geometry = input.decode(
                &contents,
                Selection {
                    instance,
                    sub,
                    first,
                    count,
                },
            )?;
            text.push_str(&geometry_draw_text(&geometry));
        }
        None if list.len() == 1 => {
            let geometry = input.decode(
                &contents,
                Selection {
                    instance,
                    sub: 0,
                    first,
                    count,
                },
            )?;
            text.push_str(&geometry_draw_text(&geometry));
        }
        None => {
            text.push_str(&draw_list_text(
                event,
                plan.label.as_str(),
                plan.indexed,
                matches!(&plan.sequence, Sequence::Indirect(_)),
                &list,
            ));
            if let Some(count) = count {
                for sub in 0..list.len() as u32 {
                    let geometry = input.decode(
                        &contents,
                        Selection {
                            instance,
                            sub,
                            first,
                            count: Some(count),
                        },
                    )?;
                    text.push_str(&geometry_draw_text(&geometry));
                }
            }
        }
    }
    Ok(lampas_replay::ProbeResult {
        value: text,
        validation: probe.validation,
    })
}
