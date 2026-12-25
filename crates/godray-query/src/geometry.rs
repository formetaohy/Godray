use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_frame::meshgeom::MeshAnalysis;
use godray_image::{Channel, ImageAspect, PixelFormat};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    PointList,
    LineList,
    LineStrip,
    TriangleList,
    TriangleStrip,
    TriangleFan,
    LineListAdjacency,
    LineStripAdjacency,
    TriangleListAdjacency,
    TriangleStripAdjacency,
    PatchList,
}

impl Topology {
    pub const fn name(self) -> &'static str {
        match self {
            Self::PointList => "point-list",
            Self::LineList => "line-list",
            Self::LineStrip => "line-strip",
            Self::TriangleList => "triangle-list",
            Self::TriangleStrip => "triangle-strip",
            Self::TriangleFan => "triangle-fan",
            Self::LineListAdjacency => "line-list-adjacency",
            Self::LineStripAdjacency => "line-strip-adjacency",
            Self::TriangleListAdjacency => "triangle-list-adjacency",
            Self::TriangleStripAdjacency => "triangle-strip-adjacency",
            Self::PatchList => "patch-list",
        }
    }

    pub const fn from_vulkan(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::PointList,
            1 => Self::LineList,
            2 => Self::LineStrip,
            3 => Self::TriangleList,
            4 => Self::TriangleStrip,
            5 => Self::TriangleFan,
            6 => Self::LineListAdjacency,
            7 => Self::LineStripAdjacency,
            8 => Self::TriangleListAdjacency,
            9 => Self::TriangleStripAdjacency,
            10 => Self::PatchList,
            _ => return None,
        })
    }

    pub const fn from_direct3d(value: u32) -> Option<Self> {
        Some(match value {
            1 => Self::PointList,
            2 => Self::LineList,
            3 => Self::LineStrip,
            4 => Self::TriangleList,
            5 => Self::TriangleStrip,
            6 => Self::TriangleFan,
            10 => Self::LineListAdjacency,
            11 => Self::LineStripAdjacency,
            12 => Self::TriangleListAdjacency,
            13 => Self::TriangleStripAdjacency,
            33..=64 => Self::PatchList,
            _ => return None,
        })
    }

    pub const fn from_metal(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::PointList,
            1 => Self::LineList,
            2 => Self::LineStrip,
            3 => Self::TriangleList,
            4 => Self::TriangleStrip,
            _ => return None,
        })
    }

    pub(crate) const fn from_direct3d_type(value: u32) -> Option<Self> {
        Some(match value {
            1 => Self::PointList,
            2 => Self::LineList,
            3 => Self::TriangleList,
            4 => Self::PatchList,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttributeAnalysis {
    pub location: u32,
    pub binding: u32,
    pub components: u8,
    pub finite: u64,
    pub non_finite: u64,
    pub min: [Option<f64>; 4],
    pub max: [Option<f64>; 4],
    pub mean: [Option<f64>; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeometryAnalysis {
    pub topology: Option<&'static str>,
    pub vertices: u32,
    pub restarts: u32,
    pub primitives: Option<u64>,
    pub degenerate: u64,
    pub leftover: u64,
    pub non_finite_rows: u64,
    pub index_range: Option<[u32; 2]>,
    pub vertex_range: Option<[u32; 2]>,
    pub attributes: Vec<AttributeAnalysis>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeometryIssue {
    pub event: u32,
    pub code: &'static str,
    pub message: String,
}

fn geometry_label(label: &str) -> String {
    crate::adapter::format::quote(label)
}

pub fn empty_draw(event: u32, label: &str, draws: &[DrawParameters]) -> Option<GeometryIssue> {
    if draws.is_empty() {
        return None;
    }
    let is_empty = |draw: &DrawParameters| draw.elements() == 0 || draw.instance_count == 0;
    if draws.len() > 1 {
        if !draws.iter().all(is_empty) {
            return None;
        }
        return Some(GeometryIssue {
            event,
            code: "empty-draw",
            message: format!(
                "event {event} draw {} issues no work: all {} sub-draw(s) are empty",
                geometry_label(label),
                draws.len()
            ),
        });
    }
    let draw = &draws[0];
    if !(draw.elements() == 0 || draw.instance_count == 0) {
        return None;
    }
    Some(GeometryIssue {
        event,
        code: "empty-draw",
        message: format!(
            "event {event} draw {} issues no work: {} element(s), {} instance(s)",
            geometry_label(label),
            draw.elements(),
            draw.instance_count
        ),
    })
}

pub fn analysis_issues(event: u32, label: &str, analysis: &GeometryAnalysis) -> Vec<GeometryIssue> {
    let mut issues = Vec::new();
    if analysis.degenerate > 0 {
        let primitives = analysis
            .primitives
            .map_or_else(|| "-".to_owned(), |count| count.to_string());
        issues.push(GeometryIssue {
            event,
            code: "degenerate-primitives",
            message: format!(
                "event {event} draw {} has {} degenerate of {primitives} primitive(s)",
                geometry_label(label),
                analysis.degenerate
            ),
        });
    }
    if analysis.non_finite_rows > 0 {
        let locations: Vec<String> = analysis
            .attributes
            .iter()
            .filter(|attribute| attribute.non_finite > 0)
            .map(|attribute| attribute.location.to_string())
            .collect();
        let detail = if locations.is_empty() {
            String::new()
        } else {
            format!(" (attribute locations {})", locations.join(","))
        };
        issues.push(GeometryIssue {
            event,
            code: "non-finite-vertices",
            message: format!(
                "event {event} draw {} has {} vertex row(s) with non-finite attributes{detail}",
                geometry_label(label),
                analysis.non_finite_rows
            ),
        });
    }
    issues
}

pub fn mesh_issues(event: u32, label: &str, analysis: &MeshAnalysis) -> Vec<GeometryIssue> {
    let mut issues = Vec::new();
    if analysis.meshlets == 0 || analysis.primitives == 0 {
        issues.push(GeometryIssue {
            event,
            code: "empty-draw",
            message: format!(
                "event {event} mesh dispatch {} emits no primitives: {} meshlet(s), {} vertices",
                geometry_label(label),
                analysis.meshlets,
                analysis.vertices
            ),
        });
    }
    if analysis.degenerate > 0 {
        issues.push(GeometryIssue {
            event,
            code: "degenerate-primitives",
            message: format!(
                "event {event} mesh dispatch {} has {} degenerate of {} primitive(s)",
                geometry_label(label),
                analysis.degenerate,
                analysis.primitives
            ),
        });
    }
    if analysis.non_finite_vertices > 0 {
        let columns: Vec<String> = analysis
            .columns
            .iter()
            .filter(|column| column.non_finite > 0)
            .map(|column| column.name.clone())
            .collect();
        let detail = if columns.is_empty() {
            String::new()
        } else {
            format!(" (columns {})", columns.join(","))
        };
        issues.push(GeometryIssue {
            event,
            code: "non-finite-vertices",
            message: format!(
                "event {event} mesh dispatch {} has {} vertex/vertices with non-finite attributes{detail}",
                geometry_label(label),
                analysis.non_finite_vertices
            ),
        });
    }
    issues
}

#[derive(Clone, Debug)]
pub struct DrawState {
    pub indexed: bool,
    pub attributes: Option<Vec<Attribute>>,
    pub bindings: Vec<Binding>,
    pub index: Option<IndexBinding>,
    pub restart: Option<u32>,
    pub topology: Option<Topology>,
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
    pub topology: Option<Topology>,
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

    pub const fn shader_stage(self) -> Option<godray_shader::reflect::ShaderStage> {
        Some(match self {
            Self::PreRasterization => return None,
            Self::Vertex => godray_shader::reflect::ShaderStage::Vertex,
            Self::TessellationControl => godray_shader::reflect::ShaderStage::TessellationControl,
            Self::TessellationEvaluation => {
                godray_shader::reflect::ShaderStage::TessellationEvaluation
            }
            Self::Geometry => godray_shader::reflect::ShaderStage::Geometry,
            Self::Mesh => godray_shader::reflect::ShaderStage::Mesh,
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
    pub analysis: GeometryAnalysis,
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
        self.decode_with(|id| contents.get(&id).map(Vec::as_slice), selection)
    }

    pub fn decode_with<'a>(
        &self,
        contents: impl Fn(ObjectId) -> Option<&'a [u8]>,
        selection: Selection,
    ) -> Result<Geometry, Error> {
        let buffer = |id: ObjectId| -> Result<&[u8], Error> {
            contents(id).ok_or(Error::MissingBufferContent { buffer: id })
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
        let topology = draw_state
            .and_then(|state| state.topology)
            .or(self.topology);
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
        let columns: Vec<Column> = selected_attributes
            .iter()
            .map(|attribute| Column {
                location: attribute.location,
                binding: attribute.binding,
                format: attribute.format.bare_name(),
                format_name: attribute.format.bare_name(),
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
        let mut analysis = AnalysisBuilder::new(&columns, topology);
        let window_end = first + count;
        for position in 0..total {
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
                if position >= first && position < window_end {
                    rows.push(Row {
                        index,
                        vertex: None,
                        values: Vec::new(),
                        restart: true,
                    });
                }
                analysis.push(index, None, true, &[]);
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
            analysis.push(index, Some(vertex), false, &values);
            if position >= first && position < window_end {
                rows.push(Row {
                    index,
                    vertex: Some(vertex),
                    values,
                    restart: false,
                });
            }
        }
        let analysis = analysis.finish();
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
            analysis,
        })
    }
}

struct AnalysisBuilder {
    topology: Option<Topology>,
    attributes: Vec<AttributeAnalysis>,
    sums: Vec<[f64; 4]>,
    counts: Vec<[u64; 4]>,
    vertices: u32,
    restarts: u32,
    primitives: Option<u64>,
    degenerate: u64,
    leftover: u64,
    non_finite_rows: u64,
    index_range: Option<[u32; 2]>,
    vertex_range: Option<[u32; 2]>,
    run: Vec<u32>,
}

impl AnalysisBuilder {
    fn new(columns: &[Column], topology: Option<Topology>) -> Self {
        Self {
            topology,
            attributes: columns
                .iter()
                .map(|column| AttributeAnalysis {
                    location: column.location,
                    binding: column.binding,
                    components: column.components,
                    finite: 0,
                    non_finite: 0,
                    min: [None; 4],
                    max: [None; 4],
                    mean: [None; 4],
                })
                .collect(),
            sums: vec![[0.0; 4]; columns.len()],
            counts: vec![[0; 4]; columns.len()],
            vertices: 0,
            restarts: 0,
            primitives: topology.map(|_| 0),
            degenerate: 0,
            leftover: 0,
            non_finite_rows: 0,
            index_range: None,
            vertex_range: None,
            run: Vec::new(),
        }
    }

    fn flush_run(&mut self) {
        if self.run.is_empty() {
            return;
        }
        if let Some(topology) = self.topology
            && let Some(count) = primitives_from_ids(
                topology,
                &self.run,
                &mut self.degenerate,
                &mut self.leftover,
            )
        {
            self.primitives = self.primitives.map(|current| current + count);
        } else if self.topology.is_some() {
            self.primitives = None;
        }
        self.run.clear();
    }

    fn push(
        &mut self,
        index: Option<u32>,
        vertex: Option<u32>,
        restart: bool,
        values: &[[f64; 4]],
    ) {
        if restart {
            self.restarts += 1;
            self.flush_run();
            return;
        }
        self.vertices += 1;
        if let Some(index) = index {
            self.index_range = Some(match self.index_range {
                Some([minimum, maximum]) => [minimum.min(index), maximum.max(index)],
                None => [index, index],
            });
        }
        match vertex {
            Some(vertex) => {
                self.vertex_range = Some(match self.vertex_range {
                    Some([minimum, maximum]) => [minimum.min(vertex), maximum.max(vertex)],
                    None => [vertex, vertex],
                });
                if self.topology.is_some() {
                    self.run.push(vertex);
                }
            }
            None => self.flush_run(),
        }
        let mut row_non_finite = false;
        for (column_index, attribute) in self.attributes.iter_mut().enumerate() {
            let values = values.get(column_index).copied().unwrap_or([0.0; 4]);
            let components = usize::from(attribute.components).min(4);
            for component in 0..components {
                let value = values[component];
                if value.is_finite() {
                    attribute.finite += 1;
                    self.sums[column_index][component] += value;
                    self.counts[column_index][component] += 1;
                    attribute.min[component] =
                        Some(attribute.min[component].map_or(value, |current| current.min(value)));
                    attribute.max[component] =
                        Some(attribute.max[component].map_or(value, |current| current.max(value)));
                } else {
                    attribute.non_finite += 1;
                    row_non_finite = true;
                }
            }
        }
        if row_non_finite {
            self.non_finite_rows += 1;
        }
    }

    fn finish(mut self) -> GeometryAnalysis {
        self.flush_run();
        for (column_index, attribute) in self.attributes.iter_mut().enumerate() {
            for component in 0..4 {
                let count = self.counts[column_index][component];
                attribute.mean[component] =
                    (count > 0).then(|| self.sums[column_index][component] / count as f64);
            }
        }
        GeometryAnalysis {
            topology: self.topology.map(Topology::name),
            vertices: self.vertices,
            restarts: self.restarts,
            primitives: self.primitives,
            degenerate: self.degenerate,
            leftover: self.leftover,
            non_finite_rows: self.non_finite_rows,
            index_range: self.index_range,
            vertex_range: self.vertex_range,
            attributes: self.attributes,
        }
    }
}

#[cfg(test)]
fn analyze(columns: &[Column], rows: &[Row], topology: Option<Topology>) -> GeometryAnalysis {
    let mut builder = AnalysisBuilder::new(columns, topology);
    for row in rows {
        builder.push(row.index, row.vertex, row.restart, &row.values);
    }
    builder.finish()
}

fn degenerate_triangle(first: Option<u32>, second: Option<u32>, third: Option<u32>) -> bool {
    let (Some(first), Some(second), Some(third)) = (first, second, third) else {
        return false;
    };
    first == second || first == third || second == third
}

fn primitives_from_ids(
    topology: Topology,
    run: &[u32],
    degenerate: &mut u64,
    leftover: &mut u64,
) -> Option<u64> {
    let count = run.len();
    let count_u64 = count as u64;
    let (size, triangles) = match topology {
        Topology::PointList => return Some(count_u64),
        Topology::LineList => (2, false),
        Topology::LineStrip => return Some(count.saturating_sub(1) as u64),
        Topology::LineListAdjacency => (4, false),
        Topology::TriangleList => (3, true),
        Topology::TriangleListAdjacency => (6, true),
        Topology::TriangleStrip => {
            let mut primitives = 0u64;
            for index in 0..count.saturating_sub(2) {
                if degenerate_triangle(Some(run[index]), Some(run[index + 1]), Some(run[index + 2]))
                {
                    *degenerate += 1;
                }
                primitives += 1;
            }
            return Some(primitives);
        }
        Topology::TriangleStripAdjacency => {
            let mut primitives = 0u64;
            for index in 0..count.saturating_sub(4) / 2 {
                let base = index * 2;
                if degenerate_triangle(Some(run[base]), Some(run[base + 2]), Some(run[base + 4])) {
                    *degenerate += 1;
                }
                primitives += 1;
            }
            return Some(primitives);
        }
        Topology::TriangleFan => {
            let mut primitives = 0u64;
            let first = run.first().copied();
            for index in 0..count.saturating_sub(2) {
                if degenerate_triangle(first, Some(run[index + 1]), Some(run[index + 2])) {
                    *degenerate += 1;
                }
                primitives += 1;
            }
            return Some(primitives);
        }
        Topology::LineStripAdjacency => {
            return Some(count.saturating_sub(2) as u64 / 2);
        }
        Topology::PatchList => return None,
    };
    let primitives = count_u64 / size as u64;
    *leftover += count_u64 % size as u64;
    if triangles {
        let step = if topology == Topology::TriangleListAdjacency {
            6
        } else {
            3
        };
        let third_offset = if step == 6 { 4 } else { 2 };
        let second_offset = if step == 6 { 2 } else { 1 };
        if run.len() >= step {
            for triangle in run.chunks_exact(step) {
                if degenerate_triangle(
                    Some(triangle[0]),
                    Some(triangle[second_offset]),
                    Some(triangle[third_offset]),
                ) {
                    *degenerate += 1;
                }
            }
        }
    }
    Some(primitives)
}
fn attribute_plan(attribute: &Attribute) -> Result<AttributePlan, Error> {
    let channels = attribute.format.aspect_channels(ImageAspect::Color).ok_or(
        Error::UnsupportedVertexFormat {
            location: attribute.location,
            format: attribute.format.bare_name(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn row(index: Option<u32>, vertex: Option<u32>, values: [f64; 3]) -> Row {
        Row {
            index,
            vertex,
            values: vec![[values[0], values[1], values[2], 1.0]],
            restart: false,
        }
    }

    #[test]
    fn analysis_reports_primitives_degenerate_and_non_finite_attributes() {
        let columns = vec![Column {
            location: 0,
            binding: 0,
            format: "R32G32B32_SFLOAT",
            format_name: "R32G32B32_SFLOAT",
            components: 3,
        }];
        let rows = vec![
            row(Some(0), Some(0), [0.0, 0.0, 0.0]),
            row(Some(1), Some(1), [1.0, 0.0, 0.0]),
            row(Some(1), Some(1), [1.0, 0.0, 0.0]),
            row(Some(2), Some(2), [f64::NAN, 0.0, 2.0]),
            Row {
                index: Some(0xffff_ffff),
                vertex: None,
                values: Vec::new(),
                restart: true,
            },
        ];
        let analysis = analyze(&columns, &rows, Some(Topology::TriangleList));
        assert_eq!(analysis.topology, Some("triangle-list"));
        assert_eq!(analysis.vertices, 4);
        assert_eq!(analysis.restarts, 1);
        assert_eq!(analysis.primitives, Some(1));
        assert_eq!(analysis.degenerate, 1);
        assert_eq!(analysis.leftover, 1);
        assert_eq!(analysis.non_finite_rows, 1);
        assert_eq!(analysis.index_range, Some([0, 2]));
        assert_eq!(analysis.vertex_range, Some([0, 2]));
        let attribute = &analysis.attributes[0];
        assert_eq!(attribute.finite, 11);
        assert_eq!(attribute.non_finite, 1);
        assert_eq!(attribute.min, [Some(0.0), Some(0.0), Some(0.0), None]);
        assert_eq!(attribute.max, [Some(1.0), Some(0.0), Some(2.0), None]);
        let issues = analysis_issues(7, "draw", &analysis);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].code, "degenerate-primitives");
        assert_eq!(issues[1].code, "non-finite-vertices");
        let empty = empty_draw(7, "draw", &[DrawParameters::direct(0, 0, 1, 0, 0, 0, 0)]).unwrap();
        assert_eq!(empty.code, "empty-draw");
    }
}
