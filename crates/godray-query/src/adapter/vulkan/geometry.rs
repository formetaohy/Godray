use std::collections::BTreeMap;
use std::path::Path;

use crate::geometry::{
    Attribute, Binding, DrawState, ExportStage, GeometryIssue, IndexBinding, IndexFormat, Input,
    Selection, analysis_issues, empty_draw, mesh_issues,
};
use godray_core::ObjectId;
use godray_frame::dgc::{GeneratedDraw, GeneratedIndexFormat, GeneratedInvocation};
use godray_frame::geometry::Error as GeometryError;
use godray_frame::{Capture, DrawCall, EventKind, Frame, VertexBindingState};
use godray_model::ContentStage;
use godray_model::vulkan::{DynamicKind, DynamicState, GeneratedAction, Object};
use godray_replay::{Boundary, BufferRange, Options};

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

struct GeneratedBase {
    vertex_buffers: Vec<VertexBindingState>,
    pipeline: Option<ObjectId>,
    dynamic_restart_enable: Option<bool>,
    dynamic_restart_index: Option<u32>,
}

enum Sequence {
    Direct(Draw),
    Multi(Vec<Draw>),
    Indirect(IndirectPlan),
    ByteCount(ByteCountPlan),
    Generated {
        invocation: std::sync::Arc<GeneratedInvocation>,
        base: GeneratedBase,
    },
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
    topology: Option<crate::geometry::Topology>,
    ranges: Vec<BufferRange>,
    pipeline: Option<ObjectId>,
}

fn attribute_plan(
    attribute: &godray_model::vulkan::VertexAttribute,
) -> Result<Attribute, GeometryError> {
    let unsupported = || GeometryError::UnsupportedVertexFormat {
        location: attribute.location,
        format: attribute.format,
    };
    let format =
        godray_image::PixelFormat::from_vulkan_raw(attribute.format).ok_or_else(unsupported)?;
    format
        .aspect_channels(godray_image::ImageAspect::Color)
        .ok_or_else(unsupported)?;
    Ok(Attribute {
        location: attribute.location,
        binding: attribute.binding,
        offset: u64::from(attribute.offset),
        format,
    })
}

fn index_format(kind: u32) -> Option<(IndexFormat, u32)> {
    match kind {
        0 => Some((IndexFormat::U16, 0xffff)),
        1 => Some((IndexFormat::U32, 0xffff_ffff)),
        1_000_264_000 => Some((IndexFormat::U8, 0xff)),
        _ => None,
    }
}

fn generated_index_format(format: GeneratedIndexFormat) -> IndexFormat {
    match format {
        GeneratedIndexFormat::U8 => IndexFormat::U8,
        GeneratedIndexFormat::U16 => IndexFormat::U16,
        GeneratedIndexFormat::U32 => IndexFormat::U32,
    }
}

fn pipeline_restart_enable(
    dynamic: Option<bool>,
    pipeline: Option<&godray_model::vulkan::GraphicsPipeline>,
) -> bool {
    match pipeline {
        Some(pipeline) => {
            let gated = pipeline.dynamic_states.contains(
                &DynamicKind::PrimitiveRestartEnable
                    .vulkan()
                    .expect("dynamic state"),
            );
            if gated {
                dynamic.unwrap_or(pipeline.primitive_restart)
            } else {
                pipeline.primitive_restart
            }
        }
        None => dynamic.unwrap_or(false),
    }
}

impl Plan {
    fn of(capture: &Capture, frame: &Frame, event: u32) -> Result<Self, GeometryError> {
        let entry = frame
            .event(event)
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
        let generated = matches!(&call, DrawCall::Generated { .. });
        let mut pipeline_id = entry.pipeline;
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
                    let fallback = match &call {
                        DrawCall::Generated { invocation, .. } => match invocation.as_ref() {
                            GeneratedInvocation::Ext { execution_set, .. } => capture
                                .objects
                                .get(*execution_set)
                                .map(|entry| &entry.object)
                                .and_then(|object| match object {
                                    Object::IndirectExecutionSet(set)
                                        if set.kind
                                            == godray_model::vulkan::indirect::EXECUTION_SET_PIPELINES =>
                                    {
                                        set.pipelines.first().copied().filter(|id| !id.is_none())
                                    }
                                    _ => None,
                                }),
                            GeneratedInvocation::Nv { .. } => None,
                        },
                        _ => None,
                    };
                    if let Some(id) = fallback {
                        let Some(Object::GraphicsPipeline(pipeline)) =
                            capture.objects.get(id).map(|entry| &entry.object)
                        else {
                            return Err(GeometryError::MissingPipelineObject { pipeline: id });
                        };
                        pipeline_id = Some(id);
                        Some(pipeline)
                    } else {
                        return Err(GeometryError::MissingPipeline { event });
                    }
                } else {
                    None
                }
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
            &[godray_model::vulkan::VertexBinding],
            &[godray_model::vulkan::VertexAttribute],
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
                if generated {
                    continue;
                }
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
                if generated {
                    continue;
                }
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
        let dynamic_restart_enable = match state.dynamic(DynamicKind::PrimitiveRestartEnable) {
            Some(DynamicState::PrimitiveRestartEnable(value)) => Some(*value),
            _ => None,
        };
        let dynamic_restart_index = match state.dynamic(DynamicKind::PrimitiveRestartIndex) {
            Some(DynamicState::PrimitiveRestartIndex(value)) => Some(*value),
            _ => None,
        };
        let topology = match pipeline {
            Some(pipeline) => {
                let raw = match state.dynamic_gated(pipeline, DynamicKind::PrimitiveTopology) {
                    Some(DynamicState::PrimitiveTopology(value)) => *value,
                    _ => pipeline.topology,
                };
                crate::geometry::Topology::from_vulkan(raw)
            }
            None => match state.dynamic(DynamicKind::PrimitiveTopology) {
                Some(DynamicState::PrimitiveTopology(value)) => {
                    crate::geometry::Topology::from_vulkan(*value)
                }
                _ => None,
            },
        };
        let indexed_call = match &call {
            DrawCall::Indexed { .. }
            | DrawCall::Indirect { indexed: true, .. }
            | DrawCall::IndirectCount { indexed: true, .. }
            | DrawCall::Multi { indexed: true, .. } => true,
            DrawCall::Generated { action, .. } => action.indexed(),
            _ => false,
        };
        let mut index_restart = None;
        let index = match (indexed_call, &state.index_buffer) {
            (true, Some(binding)) => {
                let Some((format, restart)) = index_format(binding.index_type) else {
                    return Err(GeometryError::UnsupportedIndexType {
                        event,
                        kind: binding.index_type,
                    });
                };
                let restart = dynamic_restart_index.unwrap_or(restart);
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
                        stride,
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
                        stride,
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
            DrawCall::Generated {
                invocation, action, ..
            } => {
                let indexed = match action {
                    GeneratedAction::Draw
                    | GeneratedAction::DrawIndexed
                    | GeneratedAction::DrawCount
                    | GeneratedAction::DrawIndexedCount => action.indexed(),
                    GeneratedAction::MeshTasks
                    | GeneratedAction::MeshTasksCount
                    | GeneratedAction::MeshTasksCountNv => {
                        return Err(GeometryError::UnsupportedDraw("mesh tasks"));
                    }
                    GeneratedAction::Dispatch | GeneratedAction::TraceRays => {
                        return Err(GeometryError::UnsupportedDraw(
                            "compute or ray tracing commands",
                        ));
                    }
                };
                for buffer in invocation.primary_buffers() {
                    note(buffer)?;
                }
                (
                    Sequence::Generated {
                        invocation,
                        base: GeneratedBase {
                            vertex_buffers: state.vertex_buffers.clone(),
                            pipeline: entry.pipeline,
                            dynamic_restart_enable,
                            dynamic_restart_index,
                        },
                    },
                    indexed,
                )
            }
            DrawCall::Cluster { .. } | DrawCall::ClusterIndirect { .. } => {
                return Err(GeometryError::UnsupportedDraw("cluster culling"));
            }
        };
        if indexed && index.is_none() && !generated {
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
            topology,
            ranges,
            pipeline: pipeline_id,
        })
    }

    fn ranges(&self) -> &[BufferRange] {
        &self.ranges
    }

    fn extra_buffers(
        &self,
        capture: &Capture,
        contents: &BTreeMap<ObjectId, Vec<u8>>,
    ) -> Result<Vec<BufferRange>, GeometryError> {
        let Sequence::Generated { invocation, .. } = &self.sequence else {
            return Ok(Vec::new());
        };
        let referenced = invocation
            .referenced_buffers(capture, contents)
            .map_err(GeometryError::Generated)?;
        let mut ranges = Vec::new();
        for buffer in referenced {
            if contents.contains_key(&buffer) {
                continue;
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
        }
        Ok(ranges)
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
            Sequence::Generated { .. } => Err(GeometryError::UnsupportedDraw(
                "generated commands require buffer decoding",
            )),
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

    fn generated_state(
        &self,
        capture: &Capture,
        base: &GeneratedBase,
        draw: &GeneratedDraw,
    ) -> Result<DrawState, GeometryError> {
        let selected_id = draw.pipeline.or(base.pipeline).or(self.pipeline);
        let selected_pipeline = match selected_id {
            Some(id) => match capture.objects.get(id).map(|entry| &entry.object) {
                Some(Object::GraphicsPipeline(pipeline)) => Some(pipeline.as_ref()),
                _ => return Err(GeometryError::MissingPipelineObject { pipeline: id }),
            },
            None => None,
        };
        let generated_attributes = if selected_id != self.pipeline
            && let Some(pipeline) = selected_pipeline
        {
            Some(
                pipeline
                    .vertex_attributes
                    .iter()
                    .map(attribute_plan)
                    .collect::<Result<Vec<_>, _>>()?,
            )
        } else {
            None
        };
        let attributes = generated_attributes
            .as_deref()
            .unwrap_or(self.attributes.as_slice());
        let mut raw: BTreeMap<u32, (ObjectId, u64, Option<u64>)> = base
            .vertex_buffers
            .iter()
            .map(|binding| {
                (
                    binding.binding,
                    (binding.buffer, binding.offset, binding.stride),
                )
            })
            .collect();
        for (&binding, override_binding) in &draw.bindings {
            let stride = override_binding
                .stride
                .or_else(|| raw.get(&binding).and_then(|(_, _, stride)| *stride));
            raw.insert(
                binding,
                (override_binding.buffer, override_binding.offset, stride),
            );
        }
        let mut bindings: BTreeMap<u32, Binding> = BTreeMap::new();
        for attribute in attributes {
            if bindings.contains_key(&attribute.binding) {
                continue;
            }
            let Some((buffer, offset, stride)) = raw.get(&attribute.binding).copied() else {
                continue;
            };
            let pipeline_binding = selected_pipeline.and_then(|pipeline| {
                pipeline
                    .vertex_bindings
                    .iter()
                    .find(|binding| binding.binding == attribute.binding)
            });
            bindings.insert(
                attribute.binding,
                Binding {
                    binding: attribute.binding,
                    buffer,
                    offset,
                    stride: stride
                        .or_else(|| pipeline_binding.map(|binding| u64::from(binding.stride)))
                        .unwrap_or(0),
                    per_instance: pipeline_binding.is_some_and(|binding| binding.input_rate == 1),
                    divisor: pipeline_binding.map_or(1, |binding| binding.divisor.max(1)),
                },
            );
        }
        let index = draw.index.map_or(self.index, |binding| {
            Some(IndexBinding {
                buffer: binding.buffer,
                offset: binding.offset,
                format: generated_index_format(binding.format),
            })
        });
        let restart_enabled =
            pipeline_restart_enable(base.dynamic_restart_enable, selected_pipeline);
        let restart = restart_enabled.then(|| match draw.index {
            Some(index) => index.format.restart(),
            None => base
                .dynamic_restart_index
                .or_else(|| self.index.map(|index| index.format.default_restart()))
                .unwrap_or(0xffff_ffff),
        });
        Ok(DrawState {
            indexed: draw.indexed,
            attributes: generated_attributes,
            bindings: bindings.into_values().collect(),
            index,
            restart,
            topology: None,
        })
    }

    fn direct_input(&self) -> Option<Input> {
        let draws = match &self.sequence {
            Sequence::Direct(draw) => vec![*draw],
            Sequence::Multi(draws) => draws.clone(),
            _ => return None,
        };
        let parameters = draws.iter().copied().map(Draw::parameters).collect();
        Some(Input {
            event: self.event,
            label: self.label.clone(),
            indexed: self.indexed,
            indirect: false,
            draws: parameters,
            attributes: self.attributes.clone(),
            bindings: self.bindings.clone(),
            index: self.index,
            restart: self.restart,
            topology: self.topology,
            draw_states: BTreeMap::new(),
        })
    }

    fn input(
        &self,
        capture: &Capture,
        contents: &BTreeMap<ObjectId, Vec<u8>>,
    ) -> Result<(Input, Vec<crate::DrawParameters>), GeometryError> {
        if let Sequence::Generated { invocation, base } = &self.sequence {
            let decoded = invocation
                .decode(capture, contents)
                .map_err(GeometryError::Generated)?;
            let mut draws = Vec::with_capacity(decoded.len());
            let mut draw_states = BTreeMap::new();
            for generated in &decoded {
                draws.push(Draw {
                    vertex_count: generated.vertex_count,
                    index_count: generated.index_count,
                    instance_count: generated.instance_count,
                    first_vertex: generated.first_vertex,
                    first_index: generated.first_index,
                    vertex_offset: generated.vertex_offset,
                    first_instance: generated.first_instance,
                    sub: generated.sub,
                });
                draw_states.insert(
                    generated.sub,
                    self.generated_state(capture, base, generated)?,
                );
            }
            let parameters: Vec<crate::DrawParameters> =
                draws.iter().copied().map(Draw::parameters).collect();
            let input = Input {
                event: self.event,
                label: self.label.clone(),
                indexed: self.indexed,
                indirect: true,
                draws: parameters.clone(),
                attributes: self.attributes.clone(),
                bindings: self.bindings.clone(),
                index: self.index,
                restart: self.restart,
                topology: self.topology,
                draw_states,
            };
            return Ok((input, parameters));
        }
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
            topology: self.topology,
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
    out.push_str(&crate::adapter::query_report::geometry_analysis_text(
        &geometry.analysis,
    ));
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

fn mesh_indirect_options(frame: u32, event: u32, depth: u32, validate: bool) -> Options {
    Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
        boundary: Some(Boundary {
            event,
            depth,
            resource: None,
            probe: None,
        }),
        target: None,
        frame: Some(frame),
        variant: None,
        overrides: Default::default(),
        state: Default::default(),
        image_compare: None,
    }
}

fn mesh_indirect_contents(
    capture: &Capture,
    frame: &Frame,
    frame_index: u32,
    event: u32,
    validate: bool,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let mut contents = BTreeMap::new();
    let Some(entry) = frame.event(event) else {
        return Ok(contents);
    };
    let depth = entry.depth;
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
    let mut ranges = Vec::new();
    for buffer in buffers {
        let Some(Object::Buffer(object)) = capture.objects.get(buffer).map(|entry| &entry.object)
        else {
            continue;
        };
        ranges.push(BufferRange {
            buffer,
            offset: 0,
            size: object.size,
        });
    }
    if ranges.is_empty() {
        return Ok(contents);
    }
    let options = mesh_indirect_options(frame_index, event, depth, validate);
    let probe = godray_replay::read_buffers(capture, &options, &ranges)?;
    for read in probe.value {
        contents.insert(read.buffer, read.data);
    }
    Ok(contents)
}

fn mesh_indirect_patch(
    frame: &Frame,
    event: u32,
    sub: u32,
    contents: &BTreeMap<ObjectId, Vec<u8>>,
) -> Option<godray_replay::mesh::MeshPatch> {
    let entry = frame.event(event)?;
    let call = entry.draw.clone()?;
    let mut writes = Vec::new();
    match call {
        DrawCall::MeshTasksIndirect {
            buffer,
            offset,
            draw_count,
            stride,
        } => {
            let data = contents.get(&buffer)?;
            let step = stride.max(12);
            for index in 0..draw_count {
                let base = offset.checked_add(u64::from(index) * step)?;
                let end = base.checked_add(12)?;
                let bytes = if index == sub {
                    data.get(usize::try_from(base).ok()?..usize::try_from(end).ok()?)?
                        .to_vec()
                } else {
                    vec![0u8; 12]
                };
                writes.push(godray_replay::mesh::MeshPatchWrite {
                    buffer,
                    offset: base,
                    bytes,
                });
            }
        }
        DrawCall::MeshTasksIndirectCount {
            buffer,
            offset,
            stride,
            count_buffer,
            count_offset,
            ..
        } => {
            let data = contents.get(&buffer)?;
            let base = offset.checked_add(u64::from(sub) * stride.max(12))?;
            let end = base.checked_add(12)?;
            let bytes = data
                .get(usize::try_from(base).ok()?..usize::try_from(end).ok()?)?
                .to_vec();
            writes.push(godray_replay::mesh::MeshPatchWrite {
                buffer,
                offset,
                bytes,
            });
            writes.push(godray_replay::mesh::MeshPatchWrite {
                buffer: count_buffer,
                offset: count_offset,
                bytes: 1u32.to_le_bytes().to_vec(),
            });
        }
        _ => return None,
    }
    (!writes.is_empty()).then_some(godray_replay::mesh::MeshPatch { writes })
}

fn mesh_geometry_data(
    data: &mut Capture,
    path: &Path,
    model: &Frame,
    event: u32,
    index: u32,
    validate: bool,
    sub: Option<u32>,
) -> Result<Option<godray_replay::ProbeResult<godray_frame::meshgeom::MeshGeometry>>, Error> {
    if godray_frame::meshgeom::MeshShape::of(data, model, event).is_err() {
        return Ok(None);
    }
    data.attach_content(path, |frame_id, _, stage| {
        frame_id == index && stage == ContentStage::Start
    })?;
    let contents = mesh_indirect_contents(data, model, index, event, validate)?;
    let draws = godray_replay::mesh::mesh_draws(data, index, event, &contents)?;
    let chosen = sub.unwrap_or(0);
    if chosen as usize >= draws.len() {
        return Err(godray_frame::meshgeom::Error::SubDrawOutOfRange {
            event,
            count: draws.len() as u32,
        }
        .into());
    }
    let mesh_draw = &draws[chosen as usize];
    let slots = mesh_draw.meshlets();
    let patch = mesh_indirect_patch(model, event, chosen, &contents);
    let entry = model.event(event).ok_or_else(|| Error::MissingEvent {
        path: path.to_path_buf(),
        event,
    })?;
    let extraction = godray_replay::mesh::extract(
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
        .ok_or(godray_frame::meshgeom::Error::NotMesh(event))?;
    let mut geometry =
        godray_frame::meshgeom::decode_mesh(mesh_output, &extraction.bytes, extraction.meshlets)?;
    geometry.event = event;
    Ok(Some(godray_replay::ProbeResult {
        value: geometry,
        validation: extraction.validation,
    }))
}

fn mesh_geometry_text(
    data: &mut Capture,
    path: &Path,
    model: &Frame,
    event: u32,
    index: u32,
    validate: bool,
    sub: Option<u32>,
) -> Result<Option<godray_replay::ProbeResult<(String, crate::view::GeometryView)>>, Error> {
    let Some(result) = mesh_geometry_data(data, path, model, event, index, validate, sub)? else {
        return Ok(None);
    };
    let geometry = result.value;
    let stages = super::stageio::event_stages(data, model, event);
    let mut text = crate::adapter::query_report::mesh_geometry_text(&geometry);
    text.push_str(&crate::adapter::query_report::geometry_stages_text(&stages));
    Ok(Some(godray_replay::ProbeResult {
        value: (
            text,
            crate::view::GeometryView::mesh(event, &geometry).with_stages(stages),
        ),
        validation: result.validation,
    }))
}

fn draw_issues_from_input(
    event: u32,
    label: &str,
    input: &Input,
    mut decode: impl FnMut(Selection) -> Result<crate::geometry::Geometry, crate::geometry::Error>,
) -> Vec<GeometryIssue> {
    let mut issues = Vec::new();
    if let Some(issue) = empty_draw(event, label, &input.draws) {
        issues.push(issue);
    }
    for sub in 0..input.draws.len() as u32 {
        let selection = Selection {
            instance: 0,
            sub,
            first: 0,
            count: None,
        };
        let Ok(geometry) = decode(selection) else {
            continue;
        };
        let label = if input.draws.len() > 1 {
            format!("{label} sub {sub}")
        } else {
            label.to_owned()
        };
        issues.extend(analysis_issues(event, &label, &geometry.analysis));
    }
    issues
}

fn fast_draw_geometry_issues(
    capture: &Capture,
    frame: &Frame,
    entry: &godray_frame::Event,
    position: usize,
    first_write: &BTreeMap<ObjectId, usize>,
    last_write: &BTreeMap<ObjectId, usize>,
    label: &str,
) -> Option<Vec<GeometryIssue>> {
    let event = entry.id.raw();
    let plan = Plan::of(capture, frame, event).ok()?;
    let input = plan.direct_input()?;
    let mut buffers = BTreeMap::new();
    for buffer in input.ranges() {
        let stage = match first_write.get(&buffer) {
            None => ContentStage::Start,
            Some(&first) if first >= position => ContentStage::Start,
            Some(_) => match last_write.get(&buffer) {
                Some(&last) if last < position => ContentStage::End,
                _ => return None,
            },
        };
        let content = capture.resource_content(frame.frame, buffer)?;
        let snapshot = content.at(stage)?;
        if !snapshot.is_complete() {
            return None;
        }
        let godray_model::vulkan::Content::Buffer { data, .. } = &snapshot.content else {
            return None;
        };
        buffers.insert(buffer, data.as_slice());
    }
    let issues = draw_issues_from_input(event, label, &input, |selection| {
        input.decode_with(|id| buffers.get(&id).copied(), selection)
    });
    Some(issues)
}

enum DrawContents<'a> {
    Owned(BTreeMap<ObjectId, Vec<u8>>),
    Borrowed(BTreeMap<ObjectId, &'a [u8]>),
}

impl DrawContents<'_> {
    fn get(&self, id: ObjectId) -> Option<&[u8]> {
        match self {
            Self::Owned(contents) => contents.get(&id).map(Vec::as_slice),
            Self::Borrowed(contents) => contents.get(&id).copied(),
        }
    }
}

fn direct_geometry_snapshots<'a>(
    capture: &'a Capture,
    frame: &Frame,
    event: u32,
    plan: &Plan,
) -> Option<(Input, BTreeMap<ObjectId, &'a [u8]>)> {
    let position = frame
        .events
        .binary_search_by_key(&event, |entry| entry.id.raw())
        .ok()?;
    let mut first_write: BTreeMap<ObjectId, usize> = BTreeMap::new();
    let mut last_write: BTreeMap<ObjectId, usize> = BTreeMap::new();
    for (index, entry) in frame.events.iter().enumerate() {
        for edge in entry.all_edges() {
            if edge.access.writes()
                && matches!(
                    capture
                        .objects
                        .get(edge.resource)
                        .map(|entry| &entry.object),
                    Some(godray_model::vulkan::Object::Buffer(_))
                )
            {
                first_write.entry(edge.resource).or_insert(index);
                last_write.insert(edge.resource, index);
            }
        }
    }
    let input = plan.direct_input()?;
    let mut buffers = BTreeMap::new();
    for buffer in input.ranges() {
        let stage = match first_write.get(&buffer) {
            None => ContentStage::Start,
            Some(&first) if first >= position => ContentStage::Start,
            Some(_) => match last_write.get(&buffer) {
                Some(&last) if last < position => ContentStage::End,
                _ => return None,
            },
        };
        let content = capture.resource_content(frame.frame, buffer)?;
        let snapshot = content.at(stage)?;
        if !snapshot.is_complete() {
            return None;
        }
        let godray_model::vulkan::Content::Buffer { data, .. } = &snapshot.content else {
            return None;
        };
        buffers.insert(buffer, data.as_slice());
    }
    Some((input, buffers))
}

fn draw_geometry_issues(
    capture: &mut Capture,
    frame: &Frame,
    frame_index: u32,
    event: u32,
    label: &str,
    validate: bool,
) -> Result<Vec<GeometryIssue>, Error> {
    let plan = Plan::of(capture, frame, event)?;
    let entry = frame.event(event).expect("geometry event checked present");
    let options = || Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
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
        state: Default::default(),
        image_compare: None,
    };
    let probe = godray_replay::read_buffers(capture, &options(), plan.ranges())?;
    let mut validation = probe.validation;
    let mut contents: BTreeMap<ObjectId, Vec<u8>> = probe
        .value
        .into_iter()
        .map(|read| (read.buffer, read.data))
        .collect();
    let extra = plan.extra_buffers(capture, &contents)?;
    if !extra.is_empty() {
        let extra_read = godray_replay::read_buffers(capture, &options(), &extra)?;
        godray_replay::merge_validation(&mut validation, extra_read.validation);
        for read in extra_read.value {
            contents.insert(read.buffer, read.data);
        }
    }
    let (input, _) = plan.input(capture, &contents)?;
    Ok(draw_issues_from_input(event, label, &input, |selection| {
        input.decode(&contents, selection)
    }))
}

pub fn geometry_issues(
    capture: &mut Capture,
    path: &Path,
    frame: &Frame,
    frame_index: u32,
) -> Result<Vec<GeometryIssue>, Error> {
    if capture
        .attach_content(path, |frame_id, _, _| frame_id == frame_index)
        .is_err()
    {
        return Ok(Vec::new());
    }
    let mut issues = Vec::new();
    let mut first_write: BTreeMap<ObjectId, usize> = BTreeMap::new();
    let mut last_write: BTreeMap<ObjectId, usize> = BTreeMap::new();
    for (position, event) in frame.events.iter().enumerate() {
        for edge in event.all_edges() {
            if !edge.access.writes() {
                continue;
            }
            if matches!(
                capture
                    .objects
                    .get(edge.resource)
                    .map(|entry| &entry.object),
                Some(godray_model::vulkan::Object::Buffer(_))
            ) {
                first_write.entry(edge.resource).or_insert(position);
                last_write.insert(edge.resource, position);
            }
        }
    }
    for (position, entry) in frame.events.iter().enumerate() {
        if entry.kind != EventKind::Draw {
            continue;
        }
        let event = entry.id.raw();
        let label = entry.label.clone();
        if let Ok(shape) = godray_frame::meshgeom::MeshShape::of(capture, frame, event) {
            if let godray_frame::meshgeom::MeshShape::Direct { groups } = shape
                && groups.contains(&0)
            {
                issues.push(GeometryIssue {
                    event,
                    code: "empty-draw",
                    message: format!(
                        "event {event} mesh dispatch {} issues no work: {}x{}x{} groups",
                        crate::adapter::format::quote(&label),
                        groups[0],
                        groups[1],
                        groups[2]
                    ),
                });
                continue;
            }
            if let Ok(Some(result)) =
                mesh_geometry_data(capture, path, frame, event, frame_index, false, None)
            {
                issues.extend(mesh_issues(event, &label, &result.value.analysis()));
            }
            continue;
        }
        if let Some(found) = fast_draw_geometry_issues(
            capture,
            frame,
            entry,
            position,
            &first_write,
            &last_write,
            &label,
        ) {
            issues.extend(found);
            continue;
        }
        if let Ok(found) = draw_geometry_issues(capture, frame, frame_index, event, &label, false) {
            issues.extend(found);
        }
    }
    Ok(issues)
}

fn event_has_stage(
    capture: &Capture,
    frame: &Frame,
    event: u32,
    stage: godray_shader::ShaderStage,
) -> bool {
    let Some(entry) = frame.event(event) else {
        return false;
    };
    super::constants::active_stages(capture, entry)
        .iter()
        .any(|active| active.stage == stage)
}

fn stage_missing(event: u32, stage: godray_shader::ShaderStage) -> Error {
    Error::UnsupportedQuery(format!(
        "event {event} has no {} shader stage",
        stage.name()
    ))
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
    stage: ExportStage,
    cage: bool,
    force: bool,
) -> Result<godray_replay::ProbeResult<(String, crate::view::GeometryExportView)>, Error> {
    use std::fmt::Write as _;
    capture.attach_content(path, |frame_id, _, stage| {
        frame_id == frame_index && stage == ContentStage::Start
    })?;
    let entry = frame.event(event).ok_or_else(|| Error::MissingEvent {
        path: path.to_path_buf(),
        event,
    })?;
    let depth = entry.depth;
    let mesh_pipeline = godray_frame::meshgeom::MeshShape::of(capture, frame, event).is_ok();
    let tessellation_pipeline = godray_replay::posttes::event_has_tessellation(capture, entry);
    let geometry_pipeline = godray_replay::postgs::event_has_geometry(capture, entry);
    let auto = if mesh_pipeline {
        godray_shader::ShaderStage::Mesh
    } else if geometry_pipeline {
        godray_shader::ShaderStage::Geometry
    } else if tessellation_pipeline {
        godray_shader::ShaderStage::TessellationEvaluation
    } else {
        godray_shader::ShaderStage::Vertex
    };
    let target = if cage {
        godray_shader::ShaderStage::TessellationControl
    } else {
        stage.shader_stage().unwrap_or(auto)
    };
    let (export, note, mut export_view, validation) = match target {
        godray_shader::ShaderStage::TessellationControl => {
            if !event_has_stage(capture, frame, event, target) {
                return Err(stage_missing(event, target));
            }
            let extraction =
                godray_replay::cage::extract_cage(capture, event, depth, frame_index, validate)?;
            let export = godray_frame::vsgeom::decode_export_cage(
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
                crate::view::GeometryExportView {
                    stage: Some("tessellation-control".to_owned()),
                    patches: Some(extraction.patches as usize),
                    control_points: Some(extraction.output.output_vertices),
                    instances: Some(extraction.instances),
                    ..Default::default()
                },
                extraction.validation,
            )
        }
        godray_shader::ShaderStage::Mesh => {
            if !mesh_pipeline {
                return Err(stage_missing(event, target));
            }
            let contents = mesh_indirect_contents(capture, frame, frame_index, event, validate)?;
            let draws = godray_replay::mesh::mesh_draws(capture, frame_index, event, &contents)?;
            let chosen = sub.unwrap_or(0);
            if chosen as usize >= draws.len() {
                return Err(godray_frame::meshgeom::Error::SubDrawOutOfRange {
                    event,
                    count: draws.len() as u32,
                }
                .into());
            }
            let mesh_draw = &draws[chosen as usize];
            let slots = mesh_draw.meshlets();
            let patch = mesh_indirect_patch(frame, event, chosen, &contents);
            let extraction = godray_replay::mesh::extract(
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
                .ok_or(godray_frame::meshgeom::Error::NotMesh(event))?;
            let mut geometry = godray_frame::meshgeom::decode_mesh(
                mesh_output,
                &extraction.bytes,
                extraction.meshlets,
            )?;
            geometry.event = event;
            let export =
                godray_frame::meshgeom::decode_export_mesh(&geometry).ok_or_else(|| {
                    Error::UnsupportedQuery(
                        "the mesh shader exposes no position output to export".to_owned(),
                    )
                })?;
            (
                export,
                format!("meshlets={} sub={chosen}", extraction.meshlets),
                crate::view::GeometryExportView {
                    stage: Some("mesh".to_owned()),
                    meshlets: Some(extraction.meshlets as usize),
                    sub: Some(chosen),
                    ..Default::default()
                },
                extraction.validation,
            )
        }
        godray_shader::ShaderStage::Geometry => {
            if !geometry_pipeline || !event_has_stage(capture, frame, event, target) {
                return Err(stage_missing(event, target));
            }
            let extraction = godray_replay::postgs::extract_geometry(
                capture,
                event,
                depth,
                frame_index,
                validate,
            )?;
            let (export, stream) = godray_frame::gsgeom::decode_export_geometry(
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
                crate::view::GeometryExportView {
                    stage: Some("geometry".to_owned()),
                    invocations: Some(extraction.invocations as usize),
                    emits: Some(stream.records as usize),
                    instance: Some(instance),
                    ..Default::default()
                },
                extraction.validation,
            )
        }
        godray_shader::ShaderStage::TessellationEvaluation => {
            if !tessellation_pipeline || !event_has_stage(capture, frame, event, target) {
                return Err(stage_missing(event, target));
            }
            let extraction = godray_replay::posttes::extract_tessellation(
                capture,
                event,
                depth,
                frame_index,
                validate,
            )?;
            let input = godray_frame::tessgeom::TessDecodeInput {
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
            let geometry =
                godray_frame::tessgeom::decode_tessellation(&input).map_err(|error| {
                    Error::UnsupportedQuery(format!("tessellation export: {error}"))
                })?;
            let matched = geometry.matched;
            let orphans = geometry.orphans;
            let export = godray_frame::tessgeom::export_mesh(&geometry, &extraction.output)
                .map_err(|error| {
                    Error::UnsupportedQuery(format!("tessellation export: {error}"))
                })?;
            (
                export,
                format!(
                    "patches={} matched={} unmatchedLattice={orphans}",
                    extraction.patches, matched
                ),
                crate::view::GeometryExportView {
                    stage: Some("tessellation-evaluation".to_owned()),
                    patches: Some(extraction.patches as usize),
                    matched: Some(matched as usize),
                    unmatched_lattice: Some(orphans as usize),
                    instance: Some(instance),
                    ..Default::default()
                },
                extraction.validation,
            )
        }
        godray_shader::ShaderStage::Vertex => {
            if mesh_pipeline || !event_has_stage(capture, frame, event, target) {
                return Err(stage_missing(event, target));
            }
            let extraction = godray_replay::postvs::extract_vertex_stage(
                capture,
                event,
                depth,
                frame_index,
                validate,
                target,
            )?;
            let restart = extraction.restart.is_some();
            let export = godray_frame::vsgeom::decode_export_mesh(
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
                crate::view::GeometryExportView {
                    stage: Some("vertex".to_owned()),
                    draws: Some(extraction.draws.len()),
                    instance: Some(instance),
                    ..Default::default()
                },
                extraction.validation,
            )
        }
        other => return Err(stage_missing(event, other)),
    };
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    export_view.path = out.display().to_string();
    export_view.bytes = bytes;
    export_view.vertices = export.position.len();
    export_view.primitives = export.primitive.len();
    let mut text = String::new();
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} {}",
        out.display(),
        crate::adapter::format::bytes(bytes),
        export.position.len(),
        export.primitive.len(),
        note
    );
    Ok(godray_replay::ProbeResult {
        value: (text, export_view),
        validation,
    })
}

fn geometry_output(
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
    stage: ExportStage,
    cage: bool,
    force: bool,
    json: bool,
) -> Result<godray_replay::ProbeResult<String>, Error> {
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
    let stages = super::stageio::event_stages(capture, frame, event);
    if let Some(out) = out {
        let result = export_obj_text(
            capture,
            path,
            frame,
            frame_index,
            event,
            validate,
            instance,
            sub,
            out,
            stage,
            cage,
            force,
        )?;
        let validation = result.validation;
        let value = if json {
            let view = crate::view::GeometryView::export(event, result.value.1)
                .with_stages(stages)
                .with_validation(validation.as_ref().map(crate::view::validation_view));
            crate::serde_support::json(&view)?
        } else {
            format!(
                "{}{}",
                result.value.0,
                crate::adapter::query_report::geometry_stages_text(&stages)
            )
        };
        return Ok(godray_replay::ProbeResult { value, validation });
    }
    if let Some(result) =
        mesh_geometry_text(capture, path, frame, event, frame_index, validate, sub)?
    {
        let validation = result.validation;
        let value = if json {
            let view = result
                .value
                .1
                .with_validation(validation.as_ref().map(crate::view::validation_view));
            crate::serde_support::json(&view)?
        } else {
            result.value.0
        };
        return Ok(godray_replay::ProbeResult { value, validation });
    }
    let plan = Plan::of(capture, frame, event)?;
    capture.attach_content(path, |frame_id, _, _| frame_id == frame_index)?;
    let entry = frame.event(event).expect("geometry event checked present");
    let options = || Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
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
        state: Default::default(),
        image_compare: None,
    };
    let (input, list, contents, validation) = if !validate
        && let Some((input, snapshots)) = direct_geometry_snapshots(capture, frame, event, &plan)
    {
        let list = input.draws.clone();
        (input, list, DrawContents::Borrowed(snapshots), None)
    } else {
        let probe = godray_replay::read_buffers(capture, &options(), plan.ranges())?;
        let mut validation = probe.validation;
        let mut contents: BTreeMap<ObjectId, Vec<u8>> = probe
            .value
            .into_iter()
            .map(|read| (read.buffer, read.data))
            .collect();
        let extra = plan.extra_buffers(capture, &contents)?;
        if !extra.is_empty() {
            let extra_read = godray_replay::read_buffers(capture, &options(), &extra)?;
            godray_replay::merge_validation(&mut validation, extra_read.validation);
            for read in extra_read.value {
                contents.insert(read.buffer, read.data);
            }
        }
        let (input, list) = plan.input(capture, &contents)?;
        (input, list, DrawContents::Owned(contents), validation)
    };
    let (mut text, mut view) = match sub {
        Some(sub) => {
            let geometry = input.decode_with(
                |id| contents.get(id),
                Selection {
                    instance,
                    sub,
                    first,
                    count,
                },
            )?;
            (
                geometry_draw_text(&geometry),
                crate::view::GeometryView::draw(&geometry),
            )
        }
        None if list.len() == 1 => {
            let geometry = input.decode_with(
                |id| contents.get(id),
                Selection {
                    instance,
                    sub: 0,
                    first,
                    count,
                },
            )?;
            (
                geometry_draw_text(&geometry),
                crate::view::GeometryView::draw(&geometry),
            )
        }
        None => {
            let mut text = draw_list_text(
                event,
                plan.label.as_str(),
                plan.indexed,
                matches!(
                    &plan.sequence,
                    Sequence::Indirect(_) | Sequence::Generated { .. }
                ),
                &list,
            );
            let mut geometries = Vec::new();
            if let Some(count) = count {
                for sub in 0..list.len() as u32 {
                    let geometry = input.decode_with(
                        |id| contents.get(id),
                        Selection {
                            instance,
                            sub,
                            first,
                            count: Some(count),
                        },
                    )?;
                    text.push_str(&geometry_draw_text(&geometry));
                    geometries.push((&geometry).into());
                }
            }
            (
                text,
                crate::view::GeometryView::draw_list(&input.draw_list(), geometries),
            )
        }
    };
    text.push_str(&crate::adapter::query_report::geometry_stages_text(&stages));
    view = view.with_stages(stages);
    let value = if json {
        let view = view.with_validation(validation.as_ref().map(crate::view::validation_view));
        crate::serde_support::json(&view)?
    } else {
        text
    };
    Ok(godray_replay::ProbeResult { value, validation })
}

pub fn geometry_json(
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
    stage: ExportStage,
    cage: bool,
    force: bool,
) -> Result<godray_replay::ProbeResult<String>, Error> {
    geometry_output(
        capture,
        path,
        frame,
        frame_index,
        event,
        validate,
        instance,
        sub,
        first,
        count,
        out,
        stage,
        cage,
        force,
        true,
    )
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
    stage: ExportStage,
    cage: bool,
    force: bool,
) -> Result<godray_replay::ProbeResult<String>, Error> {
    geometry_output(
        capture,
        path,
        frame,
        frame_index,
        event,
        validate,
        instance,
        sub,
        first,
        count,
        out,
        stage,
        cage,
        force,
        false,
    )
}
