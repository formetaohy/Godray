use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_image::PixelFormat;

use super::report::{GlState, apply_state_command};
use crate::adapter::Error;
use crate::frame::DrawParameters;
use crate::geometry::{Attribute, Binding, IndexBinding, IndexFormat, Input, Selection, Topology};
use godray_model::opengl as md;
use godray_opengl::Capture;

fn geometry_error(message: impl Into<String>) -> Error {
    Error::UnsupportedQuery(message.into())
}

fn topology(mode: u32) -> Option<Topology> {
    match mode {
        0x0000 => Some(Topology::PointList),
        0x0001 => Some(Topology::LineList),
        0x0003 => Some(Topology::LineStrip),
        0x0004 => Some(Topology::TriangleList),
        0x0005 => Some(Topology::TriangleStrip),
        0x0006 => Some(Topology::TriangleFan),
        0x000A => Some(Topology::LineListAdjacency),
        0x000B => Some(Topology::LineStripAdjacency),
        0x000C => Some(Topology::TriangleListAdjacency),
        0x000D => Some(Topology::TriangleStripAdjacency),
        0x000E => Some(Topology::PatchList),
        _ => None,
    }
}

fn index_format(kind: u32) -> Option<IndexFormat> {
    match kind {
        md::gl::UNSIGNED_BYTE => Some(IndexFormat::U8),
        md::gl::UNSIGNED_SHORT => Some(IndexFormat::U16),
        md::gl::UNSIGNED_INT => Some(IndexFormat::U32),
        _ => None,
    }
}

fn component_format(components: i32, formats: [PixelFormat; 4]) -> Option<PixelFormat> {
    match components {
        1 => Some(formats[0]),
        2 => Some(formats[1]),
        3 => Some(formats[2]),
        4 => Some(formats[3]),
        _ => None,
    }
}

fn vertex_format(
    kind: u32,
    components: i32,
    normalized: bool,
    integer: bool,
) -> Option<PixelFormat> {
    let generic = |float: [PixelFormat; 4],
                   uint: [PixelFormat; 4],
                   sint: [PixelFormat; 4],
                   unorm: [PixelFormat; 4],
                   snorm: [PixelFormat; 4]| {
        if integer {
            let formats = if kind == md::gl::INT { sint } else { uint };
            component_format(components, formats)
        } else if normalized && kind == md::gl::BYTE {
            component_format(components, snorm)
        } else if normalized {
            component_format(components, unorm)
        } else {
            component_format(components, float)
        }
    };
    match kind {
        md::gl::FLOAT => component_format(
            components,
            [
                PixelFormat::R32Sfloat,
                PixelFormat::R32G32Sfloat,
                PixelFormat::R32G32B32Sfloat,
                PixelFormat::R32G32B32A32Sfloat,
            ],
        ),
        md::gl::HALF_FLOAT => component_format(
            components,
            [
                PixelFormat::R16Sfloat,
                PixelFormat::R16G16Sfloat,
                PixelFormat::R16G16B16Sfloat,
                PixelFormat::R16G16B16A16Sfloat,
            ],
        ),
        md::gl::UNSIGNED_BYTE => generic(
            [
                PixelFormat::R8Unorm,
                PixelFormat::R8G8Unorm,
                PixelFormat::R8G8B8Unorm,
                PixelFormat::R8G8B8A8Unorm,
            ],
            [
                PixelFormat::R8Uint,
                PixelFormat::R8G8Uint,
                PixelFormat::R8G8B8Uint,
                PixelFormat::R8G8B8A8Uint,
            ],
            [
                PixelFormat::R8Sint,
                PixelFormat::R8G8Sint,
                PixelFormat::R8G8B8Sint,
                PixelFormat::R8G8B8A8Sint,
            ],
            [
                PixelFormat::R8Unorm,
                PixelFormat::R8G8Unorm,
                PixelFormat::R8G8B8Unorm,
                PixelFormat::R8G8B8A8Unorm,
            ],
            [
                PixelFormat::R8Snorm,
                PixelFormat::R8G8Snorm,
                PixelFormat::R8G8B8Snorm,
                PixelFormat::R8G8B8A8Snorm,
            ],
        ),
        md::gl::BYTE => generic(
            [
                PixelFormat::R8Snorm,
                PixelFormat::R8G8Snorm,
                PixelFormat::R8G8B8Snorm,
                PixelFormat::R8G8B8A8Snorm,
            ],
            [
                PixelFormat::R8Uint,
                PixelFormat::R8G8Uint,
                PixelFormat::R8G8B8Uint,
                PixelFormat::R8G8B8A8Uint,
            ],
            [
                PixelFormat::R8Sint,
                PixelFormat::R8G8Sint,
                PixelFormat::R8G8B8Sint,
                PixelFormat::R8G8B8A8Sint,
            ],
            [
                PixelFormat::R8Unorm,
                PixelFormat::R8G8Unorm,
                PixelFormat::R8G8B8Unorm,
                PixelFormat::R8G8B8A8Unorm,
            ],
            [
                PixelFormat::R8Snorm,
                PixelFormat::R8G8Snorm,
                PixelFormat::R8G8B8Snorm,
                PixelFormat::R8G8B8A8Snorm,
            ],
        ),
        md::gl::UNSIGNED_SHORT => generic(
            [
                PixelFormat::R16Unorm,
                PixelFormat::R16G16Unorm,
                PixelFormat::R16G16B16Unorm,
                PixelFormat::R16G16B16A16Unorm,
            ],
            [
                PixelFormat::R16Uint,
                PixelFormat::R16G16Uint,
                PixelFormat::R16G16B16Uint,
                PixelFormat::R16G16B16A16Uint,
            ],
            [
                PixelFormat::R16Sint,
                PixelFormat::R16G16Sint,
                PixelFormat::R16G16B16Sint,
                PixelFormat::R16G16B16A16Sint,
            ],
            [
                PixelFormat::R16Unorm,
                PixelFormat::R16G16Unorm,
                PixelFormat::R16G16B16Unorm,
                PixelFormat::R16G16B16A16Unorm,
            ],
            [
                PixelFormat::R16Snorm,
                PixelFormat::R16G16Snorm,
                PixelFormat::R16G16B16Snorm,
                PixelFormat::R16G16B16A16Snorm,
            ],
        ),
        md::gl::SHORT => generic(
            [
                PixelFormat::R16Snorm,
                PixelFormat::R16G16Snorm,
                PixelFormat::R16G16B16Snorm,
                PixelFormat::R16G16B16A16Snorm,
            ],
            [
                PixelFormat::R16Uint,
                PixelFormat::R16G16Uint,
                PixelFormat::R16G16B16Uint,
                PixelFormat::R16G16B16A16Uint,
            ],
            [
                PixelFormat::R16Sint,
                PixelFormat::R16G16Sint,
                PixelFormat::R16G16B16Sint,
                PixelFormat::R16G16B16A16Sint,
            ],
            [
                PixelFormat::R16Unorm,
                PixelFormat::R16G16Unorm,
                PixelFormat::R16G16B16Unorm,
                PixelFormat::R16G16B16A16Unorm,
            ],
            [
                PixelFormat::R16Snorm,
                PixelFormat::R16G16Snorm,
                PixelFormat::R16G16B16Snorm,
                PixelFormat::R16G16B16A16Snorm,
            ],
        ),
        md::gl::UNSIGNED_INT => component_format(
            components,
            [
                PixelFormat::R32Uint,
                PixelFormat::R32G32Uint,
                PixelFormat::R32G32B32Uint,
                PixelFormat::R32G32B32A32Uint,
            ],
        ),
        md::gl::INT => component_format(
            components,
            [
                PixelFormat::R32Sint,
                PixelFormat::R32G32Sint,
                PixelFormat::R32G32B32Sint,
                PixelFormat::R32G32B32A32Sint,
            ],
        ),
        _ => None,
    }
}

pub struct GeometryInput {
    pub input: Input,
    pub inline: BTreeMap<ObjectId, Vec<u8>>,
    indirect: Option<IndirectDraw>,
}

struct IndirectDraw {
    buffer: ObjectId,
    offset: u64,
    count: u32,
    indexed: bool,
}

impl GeometryInput {
    pub fn readback(&self) -> Vec<ObjectId> {
        let mut resources = self.input.ranges();
        if let Some(indirect) = &self.indirect
            && !resources.contains(&indirect.buffer)
        {
            resources.push(indirect.buffer);
        }
        resources
    }

    pub fn resolve(&mut self, contents: &BTreeMap<ObjectId, Vec<u8>>) -> Result<(), Error> {
        let Some(indirect) = &self.indirect else {
            return Ok(());
        };
        let data = contents.get(&indirect.buffer).ok_or_else(|| {
            geometry_error(format!(
                "indirect draw buffer {} has no content",
                indirect.buffer.raw()
            ))
        })?;
        let stride = if indirect.indexed { 20u64 } else { 16u64 };
        let mut draws = Vec::with_capacity(indirect.count as usize);
        for index in 0..indirect.count {
            let start = indirect
                .offset
                .checked_add(u64::from(index) * stride)
                .and_then(|offset| usize::try_from(offset).ok())
                .ok_or_else(|| geometry_error("indirect draw offset overflows"))?;
            let end = start
                .checked_add(stride as usize)
                .ok_or_else(|| geometry_error("indirect draw range overflows"))?;
            let bytes = data.get(start..end).ok_or_else(|| {
                geometry_error(format!(
                    "indirect draw {} at offset {} exceeds buffer size {}",
                    index,
                    indirect.offset,
                    data.len()
                ))
            })?;
            let word = |slot: usize| -> u32 {
                let offset = slot * 4;
                u32::from_le_bytes([
                    bytes[offset],
                    bytes[offset + 1],
                    bytes[offset + 2],
                    bytes[offset + 3],
                ])
            };
            let draw = if indirect.indexed {
                DrawParameters::direct(0, word(0), word(1), 0, word(2), word(3) as i32, word(4))
            } else {
                DrawParameters::direct(word(0), 0, word(1), word(2), 0, 0, word(3))
            };
            draws.push(draw);
        }
        self.input.draws = draws;
        Ok(())
    }

    pub fn text(
        &self,
        contents: &BTreeMap<ObjectId, Vec<u8>>,
        instance: u32,
        sub: Option<u32>,
        first: u32,
        count: Option<u32>,
    ) -> Result<String, Error> {
        let selection = Selection {
            instance,
            sub: sub.unwrap_or(0),
            first,
            count,
        };
        let input = &self.input;
        let geometry = input.decode_with(
            |id| {
                self.inline
                    .get(&id)
                    .map(Vec::as_slice)
                    .or_else(|| contents.get(&id).map(Vec::as_slice))
            },
            selection,
        )?;
        if input.draws.len() > 1 && sub.is_none() {
            let list = input.draw_list();
            let mut text = crate::adapter::query_report::geometry_draws_text(&list);
            text.push_str(&crate::adapter::query_report::geometry_text(&geometry));
            return Ok(text);
        }
        Ok(crate::adapter::query_report::geometry_text(&geometry))
    }
}

pub fn geometry_export_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    out: &std::path::Path,
    force: bool,
) -> Result<String, Error> {
    use godray_vulkan::frame::vsgeom::{ExportMesh, Primitive, PrimitiveKind};
    let exported = godray_opengl::export_mesh(capture, frame, event, instance, validate)?;
    let mut kind: Option<PrimitiveKind> = None;
    let mut mixed = false;
    for primitive in &exported.primitives {
        let current = match primitive.kind {
            godray_opengl::ExportPrimitiveKind::Point => PrimitiveKind::Point,
            godray_opengl::ExportPrimitiveKind::Line => PrimitiveKind::Line,
            godray_opengl::ExportPrimitiveKind::Triangle => PrimitiveKind::Triangle,
        };
        match kind {
            None => kind = Some(current),
            Some(existing) if existing != current => mixed = true,
            Some(_) => {}
        }
    }
    let mesh = ExportMesh {
        position: exported
            .positions
            .iter()
            .map(|position| {
                [
                    f64::from(position[0]),
                    f64::from(position[1]),
                    f64::from(position[2]),
                ]
            })
            .collect(),
        normal: Vec::new(),
        uv: Vec::new(),
        primitive: exported
            .primitives
            .iter()
            .map(|primitive| Primitive {
                kind: match primitive.kind {
                    godray_opengl::ExportPrimitiveKind::Point => PrimitiveKind::Point,
                    godray_opengl::ExportPrimitiveKind::Line => PrimitiveKind::Line,
                    godray_opengl::ExportPrimitiveKind::Triangle => PrimitiveKind::Triangle,
                },
                vertex: primitive.vertices.clone(),
            })
            .collect(),
    };
    let text_obj = mesh.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    let kind = match kind {
        Some(PrimitiveKind::Point) if !mixed => "point",
        Some(PrimitiveKind::Line) if !mixed => "line",
        Some(PrimitiveKind::Triangle) if !mixed => "triangle",
        _ => "mixed",
    };
    Ok(format!(
        "wrote {} {} obj vertices={} primitives={} stream={} instances={} instance={instance} mesh stage=vertex\n",
        out.display(),
        crate::adapter::format::bytes(bytes),
        mesh.position.len(),
        mesh.primitive.len(),
        kind,
        exported.instances
    ))
}

pub fn geometry_input(capture: &Capture, frame: u32, event: u32) -> Result<GeometryInput, Error> {
    let entry = capture
        .frames
        .get(&frame)
        .ok_or_else(|| geometry_error(format!("frame {frame} is missing")))?;
    let position = event
        .checked_sub(1)
        .and_then(|index| entry.commands.get(index as usize))
        .ok_or_else(|| geometry_error(format!("event {event} is missing")))?;
    let label = super::command_description(position);
    let mut state = GlState::new(capture);
    for command in &entry.commands[..event as usize - 1] {
        apply_state_command(capture, &mut state, command);
    }
    let mode = match position {
        md::Command::DrawArrays { mode, .. }
        | md::Command::DrawElements { mode, .. }
        | md::Command::DrawArraysIndirect { mode, .. }
        | md::Command::DrawElementsIndirect { mode, .. } => *mode,
        _ => {
            return Err(geometry_error(format!(
                "event {event} is not an OpenGL draw that geometry can decode"
            )));
        }
    };
    let topology = topology(mode);
    let indexed = matches!(
        position,
        md::Command::DrawElements { .. } | md::Command::DrawElementsIndirect { .. }
    );
    let mut inline = BTreeMap::new();
    let mut next_synthetic = 0x8000_0000u32;
    let mut synthetic = |data: &[u8]| {
        let id = ObjectId::from_raw(next_synthetic);
        next_synthetic = next_synthetic.wrapping_add(1);
        inline.insert(id, data.to_vec());
        id
    };
    let mut indirect = None;
    let (draw, index) = match position {
        md::Command::DrawArrays {
            first,
            count,
            instance_count,
            base_instance,
            ..
        } => (
            DrawParameters::direct(
                *count,
                0,
                *instance_count,
                u32::try_from(*first).map_err(|_| {
                    geometry_error(format!("event {event} draws from negative vertex {first}"))
                })?,
                0,
                0,
                *base_instance,
            ),
            None,
        ),
        md::Command::DrawElements {
            count,
            instance_count,
            kind,
            indices,
            base_vertex,
            base_instance,
            ..
        } => {
            let format = index_format(*kind).ok_or_else(|| {
                geometry_error(format!(
                    "event {event} uses index type 0x{kind:x} which geometry cannot decode"
                ))
            })?;
            let (buffer, offset) = match indices {
                md::DrawIndices::Buffer { offset } => {
                    let buffer = state
                        .vaos
                        .get(&state.current_vao)
                        .map(|vao| vao.element_buffer)
                        .filter(|buffer| !buffer.is_none())
                        .ok_or_else(|| {
                            geometry_error(format!("event {event} has no element array buffer"))
                        })?;
                    (buffer, *offset)
                }
                md::DrawIndices::Client(data) => (synthetic(data), 0),
            };
            (
                DrawParameters::direct(
                    0,
                    *count,
                    *instance_count,
                    0,
                    0,
                    *base_vertex,
                    *base_instance,
                ),
                Some(IndexBinding {
                    buffer,
                    offset,
                    format,
                }),
            )
        }
        md::Command::DrawArraysIndirect {
            buffer,
            offset,
            count,
            ..
        } => {
            indirect = Some(IndirectDraw {
                buffer: *buffer,
                offset: *offset,
                count: *count,
                indexed: false,
            });
            (DrawParameters::direct(0, 0, 0, 0, 0, 0, 0), None)
        }
        md::Command::DrawElementsIndirect {
            kind,
            buffer,
            offset,
            count,
            ..
        } => {
            let format = index_format(*kind).ok_or_else(|| {
                geometry_error(format!(
                    "event {event} uses index type 0x{kind:x} which geometry cannot decode"
                ))
            })?;
            let index_buffer = state
                .vaos
                .get(&state.current_vao)
                .map(|vao| vao.element_buffer)
                .filter(|buffer| !buffer.is_none())
                .ok_or_else(|| {
                    geometry_error(format!("event {event} has no element array buffer"))
                })?;
            indirect = Some(IndirectDraw {
                buffer: *buffer,
                offset: *offset,
                count: *count,
                indexed: true,
            });
            (
                DrawParameters::direct(0, 0, 0, 0, 0, 0, 0),
                Some(IndexBinding {
                    buffer: index_buffer,
                    offset: 0,
                    format,
                }),
            )
        }
        _ => unreachable!("draw command checked above"),
    };
    let client_arrays: &[md::ClientArray] = match position {
        md::Command::DrawArrays { client_arrays, .. }
        | md::Command::DrawElements { client_arrays, .. } => client_arrays,
        md::Command::DrawArraysIndirect { .. } | md::Command::DrawElementsIndirect { .. } => &[],
        _ => unreachable!("draw command checked above"),
    };
    let vao = state
        .vaos
        .get(&state.current_vao)
        .cloned()
        .unwrap_or_default();
    let mut attributes = Vec::new();
    let mut binding_map: BTreeMap<u32, Binding> = BTreeMap::new();
    for (&location, attrib) in &vao.attribs {
        if !attrib.enabled {
            continue;
        }
        let format = vertex_format(attrib.kind, attrib.size, attrib.normalized, attrib.integer)
            .ok_or_else(|| {
                geometry_error(format!(
                    "event {event} attribute {location} uses unsupported type 0x{:x} size {}",
                    attrib.kind, attrib.size
                ))
            })?;
        let element_bytes = u64::from(format.block().bytes);
        let (binding_index, buffer, binding_offset, stride, divisor, attribute_offset) = if attrib
            .bound_storage
        {
            let Some(bound) = vao.bindings.get(&attrib.binding) else {
                continue;
            };
            if bound.buffer.is_none() {
                continue;
            }
            (
                attrib.binding,
                bound.buffer,
                bound.offset,
                u64::from(bound.stride),
                bound.divisor,
                attrib.offset,
            )
        } else if attrib.buffer.is_none() {
            let Some(client) = client_arrays.iter().find(|array| array.index == location) else {
                continue;
            };
            let buffer = synthetic(&client.data);
            let stride = if attrib.stride > 0 {
                attrib.stride as u64
            } else {
                element_bytes
            };
            (location, buffer, 0, stride, attrib.divisor, 0)
        } else {
            let stride = if attrib.stride > 0 {
                attrib.stride as u64
            } else {
                element_bytes
            };
            (
                location,
                attrib.buffer,
                0,
                stride,
                attrib.divisor,
                attrib.offset,
            )
        };
        attributes.push(Attribute {
            location,
            binding: binding_index,
            offset: attribute_offset,
            format,
        });
        binding_map.entry(binding_index).or_insert(Binding {
            binding: binding_index,
            buffer,
            offset: binding_offset,
            stride,
            per_instance: divisor > 0,
            divisor,
        });
    }
    let restart = if let Some(index) = &index {
        if state.enabled(md::gl::PRIMITIVE_RESTART_FIXED_INDEX) {
            Some(index.format.default_restart())
        } else if state.enabled(md::gl::PRIMITIVE_RESTART) {
            Some(state.primitive_restart_index)
        } else {
            None
        }
    } else {
        None
    };
    Ok(GeometryInput {
        input: Input {
            event,
            label,
            indexed,
            indirect: indirect.is_some(),
            draws: if indirect.is_some() {
                Vec::new()
            } else {
                vec![draw]
            },
            attributes,
            bindings: binding_map.into_values().collect(),
            index,
            restart,
            topology,
            draw_states: BTreeMap::new(),
        },
        inline,
        indirect,
    })
}
