use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_image::{Channel, ImageAspect, PixelFormat};
use thiserror::Error;

use crate::DrawParameters;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error(
        "event {event} issues {count} draw(s); pass --sub with a value below {count} to choose one"
    )]
    SubDrawOutOfRange { event: u32, count: u32 },
    #[error(
        "event {event} draws {count} instance(s); pass --instance with a value below {count} to choose one"
    )]
    InstanceOutOfRange { event: u32, count: u32 },
    #[error("event {event} uses an index format of {bytes} byte(s), which geometry cannot decode")]
    UnsupportedIndexType { event: u32, bytes: u32 },
    #[error("event {event} is indexed but has no index buffer")]
    MissingIndexBuffer { event: u32 },
    #[error(
        "vertex attribute {location} uses format {format}, which geometry cannot decode as numeric vertex data"
    )]
    UnsupportedVertexFormat { location: u32, format: &'static str },
    #[error("vertex attribute {location} refers to binding {binding}, which the draw never bound")]
    MissingVertexBinding { location: u32, binding: u32 },
    #[error("the capture holds no content for buffer {}", buffer.raw())]
    MissingBufferContent { buffer: ObjectId },
    #[error(
        "event {event} binds an index buffer but its {size} bytes cannot hold the drawn indices"
    )]
    IndexOverrun { event: u32, size: u64 },
    #[error(
        "buffer {buffer} holds {limit} bytes, but fetching vertex {vertex} attribute {location} reads {size} bytes from offset {offset}"
    )]
    BufferOverrun {
        buffer: u32,
        vertex: u32,
        location: u32,
        offset: u64,
        size: u64,
        limit: u64,
    },
    #[error(
        "index {index} at draw position {position} resolves to vertex {vertex}, which no vertex buffer can address"
    )]
    VertexOverflow {
        index: u32,
        position: u32,
        vertex: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexFormat {
    U8,
    U16,
    U32,
}

impl IndexFormat {
    pub const fn bytes(self) -> u32 {
        match self {
            Self::U8 => 1,
            Self::U16 => 2,
            Self::U32 => 4,
        }
    }

    pub const fn from_bytes(bytes: u32) -> Option<Self> {
        match bytes {
            1 => Some(Self::U8),
            2 => Some(Self::U16),
            4 => Some(Self::U32),
            _ => None,
        }
    }

    pub const fn default_restart(self) -> u32 {
        match self {
            Self::U8 => 0xff,
            Self::U16 => 0xffff,
            Self::U32 => 0xffff_ffff,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Attribute {
    pub location: u32,
    pub binding: u32,
    pub offset: u64,
    pub format: PixelFormat,
}

#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pub binding: u32,
    pub buffer: ObjectId,
    pub offset: u64,
    pub stride: u64,
    pub per_instance: bool,
    pub divisor: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct IndexBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub format: IndexFormat,
}

#[derive(Clone, Debug)]
pub struct DrawState {
    pub indexed: bool,
    pub attributes: Option<Vec<Attribute>>,
    pub bindings: Vec<Binding>,
    pub index: Option<IndexBinding>,
    pub restart: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Input {
    pub event: u32,
    pub label: String,
    pub indexed: bool,
    pub indirect: bool,
    pub draws: Vec<DrawParameters>,
    pub attributes: Vec<Attribute>,
    pub bindings: Vec<Binding>,
    pub index: Option<IndexBinding>,
    pub restart: Option<u32>,
    pub draw_states: BTreeMap<u32, DrawState>,
}

impl Input {
    pub fn ranges(&self) -> Vec<ObjectId> {
        let mut buffers = Vec::new();
        let mut push = |buffer: ObjectId| {
            if !buffers.contains(&buffer) {
                buffers.push(buffer);
            }
        };
        for binding in &self.bindings {
            push(binding.buffer);
        }
        if let Some(index) = self.index {
            push(index.buffer);
        }
        for state in self.draw_states.values() {
            for binding in &state.bindings {
                push(binding.buffer);
            }
            if let Some(index) = state.index {
                push(index.buffer);
            }
        }
        buffers
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Selection {
    pub instance: u32,
    pub sub: u32,
    pub first: u32,
    pub count: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportStage {
    #[default]
    PreRasterization,
    Vertex,
    TessellationControl,
    TessellationEvaluation,
    Geometry,
    Mesh,
}

impl ExportStage {
    pub const fn name(self) -> &'static str {
        match self {
            Self::PreRasterization => "pre-rasterization",
            Self::Vertex => "vertex",
            Self::TessellationControl => "tessellation-control",
            Self::TessellationEvaluation => "tessellation-evaluation",
            Self::Geometry => "geometry",
            Self::Mesh => "mesh",
        }
    }

    pub const fn shader_stage(self) -> Option<lampas_shader::reflect::ShaderStage> {
        Some(match self {
            Self::PreRasterization => return None,
            Self::Vertex => lampas_shader::reflect::ShaderStage::Vertex,
            Self::TessellationControl => lampas_shader::reflect::ShaderStage::TessellationControl,
            Self::TessellationEvaluation => {
                lampas_shader::reflect::ShaderStage::TessellationEvaluation
            }
            Self::Geometry => lampas_shader::reflect::ShaderStage::Geometry,
            Self::Mesh => lampas_shader::reflect::ShaderStage::Mesh,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub location: u32,
    pub binding: u32,
    pub format: &'static str,
    pub format_name: &'static str,
    pub components: u8,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub index: Option<u32>,
    pub vertex: Option<u32>,
    pub values: Vec<[f64; 4]>,
    pub restart: bool,
}

#[derive(Clone, Debug)]
pub struct DrawList {
    pub event: u32,
    pub label: String,
    pub indexed: bool,
    pub indirect: bool,
    pub draws: Vec<DrawParameters>,
}

#[derive(Clone, Debug)]
pub struct Geometry {
    pub event: u32,
    pub label: String,
    pub indexed: bool,
    pub indirect: bool,
    pub draws: u32,
    pub draw: DrawParameters,
    pub instance: u32,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    pub skipped: u32,
}

#[derive(Clone, Copy)]
struct AttributePlan {
    location: u32,
    binding: u32,
    offset: u64,
    bytes: u32,
    format: PixelFormat,
    channels: &'static [Channel],
}

impl Input {
    pub fn draw_list(&self) -> DrawList {
        DrawList {
            event: self.event,
            label: self.label.clone(),
            indexed: self.indexed,
            indirect: self.indirect,
            draws: self.draws.clone(),
        }
    }

    pub fn decode(
        &self,
        contents: &BTreeMap<ObjectId, Vec<u8>>,
        selection: Selection,
    ) -> Result<Geometry, Error> {
        let buffer = |id: ObjectId| -> Result<&[u8], Error> {
            contents
                .get(&id)
                .map(Vec::as_slice)
                .ok_or(Error::MissingBufferContent { buffer: id })
        };
        let draw = *self
            .draws
            .get(selection.sub as usize)
            .ok_or(Error::SubDrawOutOfRange {
                event: self.event,
                count: self.draws.len() as u32,
            })?;
        if selection.instance >= draw.instance_count {
            return Err(Error::InstanceOutOfRange {
                event: self.event,
                count: draw.instance_count,
            });
        }
        let attributes: Vec<AttributePlan> = self
            .attributes
            .iter()
            .map(attribute_plan)
            .collect::<Result<Vec<_>, Error>>()?;
        let draw_state = self.draw_states.get(&selection.sub);
        let selected_attributes = match draw_state.and_then(|state| state.attributes.as_ref()) {
            Some(attributes) => attributes
                .iter()
                .map(attribute_plan)
                .collect::<Result<Vec<_>, Error>>()?,
            None => attributes,
        };
        let indexed = draw_state.map_or(self.indexed, |state| state.indexed);
        let bindings =
            draw_state.map_or(self.bindings.as_slice(), |state| state.bindings.as_slice());
        let index = draw_state.map_or(self.index, |state| state.index);
        let restart = draw_state.map_or(self.restart, |state| state.restart);
        let indices = match index {
            Some(index) if indexed => {
                let bytes = index.format.bytes();
                let data = buffer(index.buffer)?;
                let start = index
                    .offset
                    .checked_add(u64::from(draw.first_index) * u64::from(bytes))
                    .ok_or(Error::IndexOverrun {
                        event: self.event,
                        size: data.len() as u64,
                    })?;
                let size = u64::from(draw.index_count) * u64::from(bytes);
                let end = start.checked_add(size).ok_or(Error::IndexOverrun {
                    event: self.event,
                    size: data.len() as u64,
                })?;
                if end > data.len() as u64 {
                    return Err(Error::IndexOverrun {
                        event: self.event,
                        size: data.len() as u64,
                    });
                }
                let mut values = Vec::with_capacity(draw.index_count as usize);
                for position in 0..draw.index_count {
                    let offset = (start + u64::from(position) * u64::from(bytes)) as usize;
                    values.push(match index.format {
                        IndexFormat::U8 => u32::from(data[offset]),
                        IndexFormat::U16 => {
                            u32::from(u16::from_le_bytes([data[offset], data[offset + 1]]))
                        }
                        IndexFormat::U32 => u32::from_le_bytes([
                            data[offset],
                            data[offset + 1],
                            data[offset + 2],
                            data[offset + 3],
                        ]),
                    });
                }
                Some(values)
            }
            _ => None,
        };
        if indexed && indices.is_none() {
            return Err(Error::MissingIndexBuffer { event: self.event });
        }
        let columns = selected_attributes
            .iter()
            .map(|attribute| Column {
                location: attribute.location,
                binding: attribute.binding,
                format: attribute.format.bare_name(),
                format_name: attribute.format.name(),
                components: component_count(attribute.channels),
            })
            .collect();
        let instance = draw.first_instance.checked_add(selection.instance).ok_or(
            Error::InstanceOutOfRange {
                event: self.event,
                count: draw.instance_count,
            },
        )?;
        let total = draw.elements();
        let first = selection.first.min(total);
        let available = total - first;
        let count = selection.count.unwrap_or(available).min(available);
        let mut rows = Vec::with_capacity(count as usize);
        for position in first..first + count {
            let (index, vertex, restart) = if let Some(values) = &indices {
                let value = values[position as usize];
                let restart = restart.is_some_and(|sentinel| value == sentinel);
                (
                    Some(value),
                    i64::from(value) + i64::from(draw.vertex_offset),
                    restart,
                )
            } else {
                (
                    None,
                    i64::from(draw.first_vertex) + i64::from(position),
                    false,
                )
            };
            if restart {
                rows.push(Row {
                    index,
                    vertex: None,
                    values: Vec::new(),
                    restart: true,
                });
                continue;
            }
            let vertex = u32::try_from(vertex).map_err(|_| Error::VertexOverflow {
                index: index.unwrap_or(position),
                position,
                vertex,
            })?;
            let mut values = Vec::with_capacity(selected_attributes.len());
            for attribute in &selected_attributes {
                let binding = bindings
                    .iter()
                    .find(|binding| binding.binding == attribute.binding)
                    .ok_or(Error::MissingVertexBinding {
                        location: attribute.location,
                        binding: attribute.binding,
                    })?;
                let element = if binding.per_instance {
                    u64::from(instance / binding.divisor.max(1))
                } else {
                    u64::from(vertex)
                };
                let offset = binding
                    .offset
                    .saturating_add(element.saturating_mul(binding.stride))
                    .saturating_add(attribute.offset);
                let data = buffer(binding.buffer)?;
                let size = attribute.bytes;
                let end = offset.saturating_add(u64::from(size));
                if end > data.len() as u64 {
                    return Err(Error::BufferOverrun {
                        buffer: binding.buffer.raw(),
                        vertex,
                        location: attribute.location,
                        offset,
                        size: u64::from(size),
                        limit: data.len() as u64,
                    });
                }
                values.push(decode_attribute(
                    attribute.channels,
                    &data[offset as usize..end as usize],
                ));
            }
            rows.push(Row {
                index,
                vertex: Some(vertex),
                values,
                restart: false,
            });
        }
        Ok(Geometry {
            event: self.event,
            label: self.label.clone(),
            indexed,
            indirect: self.indirect,
            draws: self.draws.len() as u32,
            draw,
            instance,
            columns,
            rows,
            skipped: total - count,
        })
    }
}

fn attribute_plan(attribute: &Attribute) -> Result<AttributePlan, Error> {
    let channels = attribute.format.aspect_channels(ImageAspect::Color).ok_or(
        Error::UnsupportedVertexFormat {
            location: attribute.location,
            format: attribute.format.name(),
        },
    )?;
    Ok(AttributePlan {
        location: attribute.location,
        binding: attribute.binding,
        offset: attribute.offset,
        bytes: attribute.format.block().bytes,
        format: attribute.format,
        channels,
    })
}

fn component_count(channels: &[Channel]) -> u8 {
    channels
        .iter()
        .filter(|channel| !channel.role.is_padding())
        .count() as u8
}

fn decode_attribute(channels: &[Channel], pixel: &[u8]) -> [f64; 4] {
    let mut out = [0f64; 4];
    for channel in channels {
        let value = channel.value(pixel);
        for slot in channel.role.write_slots() {
            out[*slot] = value;
        }
    }
    out
}
