use serde::Serialize;

use crate::DrawParameters;
use crate::geometry::{Column, DrawList, Geometry};
use crate::view::ValidationView;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GeometryStageColumnView {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    pub components: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub array: Option<u32>,
    #[serde(skip_serializing_if = "is_false")]
    pub patch: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub per_primitive: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub flat: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub no_perspective: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub centroid: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub sample: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub interpolation_known: bool,
    #[serde(skip)]
    pub used: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl GeometryStageColumnView {
    pub fn from_stage(column: &godray_shader::stageio::StageColumn) -> Self {
        Self {
            name: column.name.clone(),
            semantic: column.semantic.clone(),
            location: column.location,
            component: column.component,
            format: Some(column.format.clone()),
            builtin: column.builtin.clone(),
            components: column.components,
            array: column.array,
            patch: column.patch,
            per_primitive: column.per_primitive,
            flat: column.flat,
            no_perspective: column.no_perspective,
            centroid: column.centroid,
            sample: column.sample,
            interpolation_known: column.interpolation_known,
            used: column.used,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GeometryStageView {
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<GeometryStageColumnView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<GeometryStageColumnView>,
}

impl GeometryStageView {
    pub fn of(
        stage: godray_shader::reflect::ShaderStage,
        entry: Option<String>,
        io: godray_shader::stageio::StageIo,
    ) -> Self {
        Self {
            stage: stage.name().replace(' ', "-"),
            entry: entry.filter(|entry| !entry.is_empty()),
            inputs: io
                .inputs
                .iter()
                .map(GeometryStageColumnView::from_stage)
                .collect(),
            outputs: io
                .outputs
                .iter()
                .map(GeometryStageColumnView::from_stage)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GeometryColumnView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    pub components: u8,
}

impl GeometryColumnView {
    pub fn from_column(column: &Column) -> Self {
        Self {
            name: None,
            location: Some(column.location),
            binding: Some(column.binding),
            format: Some(column.format_name.to_owned()),
            builtin: None,
            components: column.components,
        }
    }

    pub fn from_mesh(column: &godray_vulkan::frame::meshgeom::MeshColumn) -> Self {
        Self {
            name: Some(column.name.clone()),
            location: column.location,
            binding: None,
            format: None,
            builtin: column.built_in.clone(),
            components: column.components,
        }
    }

    pub fn from_vertex(column: &godray_vulkan::frame::vsgeom::VertexColumn) -> Self {
        Self {
            name: Some(column.name.clone()),
            location: column.location,
            binding: None,
            format: None,
            builtin: column.built_in.clone(),
            components: column.components,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GeometryRowView {
    pub index: Option<u32>,
    pub vertex: Option<u32>,
    pub restart: bool,
    pub values: Vec<[f64; 4]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GeometryDrawParametersView {
    pub sub: u32,
    pub vertex_count: u32,
    pub index_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}

impl From<&DrawParameters> for GeometryDrawParametersView {
    fn from(draw: &DrawParameters) -> Self {
        Self {
            sub: draw.sub,
            vertex_count: draw.vertex_count,
            index_count: draw.index_count,
            instance_count: draw.instance_count,
            first_vertex: draw.first_vertex,
            first_index: draw.first_index,
            vertex_offset: draw.vertex_offset,
            first_instance: draw.first_instance,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GeometryAttributeAnalysisView {
    pub location: u32,
    pub binding: u32,
    pub components: u8,
    pub finite: u64,
    pub non_finite: u64,
    pub min: [Option<f64>; 4],
    pub max: [Option<f64>; 4],
    pub mean: [Option<f64>; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GeometryAnalysisView {
    pub topology: Option<String>,
    pub vertices: u32,
    pub restarts: u32,
    pub primitives: Option<u64>,
    pub degenerate: u64,
    pub leftover: u64,
    pub non_finite_rows: u64,
    pub index_range: Option<[u32; 2]>,
    pub vertex_range: Option<[u32; 2]>,
    pub attributes: Vec<GeometryAttributeAnalysisView>,
}

impl From<&crate::geometry::GeometryAnalysis> for GeometryAnalysisView {
    fn from(value: &crate::geometry::GeometryAnalysis) -> Self {
        Self {
            topology: value.topology.map(str::to_owned),
            vertices: value.vertices,
            restarts: value.restarts,
            primitives: value.primitives,
            degenerate: value.degenerate,
            leftover: value.leftover,
            non_finite_rows: value.non_finite_rows,
            index_range: value.index_range,
            vertex_range: value.vertex_range,
            attributes: value
                .attributes
                .iter()
                .map(|attribute| GeometryAttributeAnalysisView {
                    location: attribute.location,
                    binding: attribute.binding,
                    components: attribute.components,
                    finite: attribute.finite,
                    non_finite: attribute.non_finite,
                    min: attribute.min,
                    max: attribute.max,
                    mean: attribute.mean,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GeometryDrawView {
    pub event: u32,
    pub label: String,
    pub indexed: bool,
    pub indirect: bool,
    pub sub: u32,
    pub subdraws: u32,
    pub elements: u32,
    pub instances: u32,
    pub instance: u32,
    pub first_instance: u32,
    pub first_element: u32,
    pub vertex_offset: i32,
    pub columns: Vec<GeometryColumnView>,
    pub rows: Vec<GeometryRowView>,
    pub shown: usize,
    pub skipped: u32,
    pub analysis: GeometryAnalysisView,
}

impl From<&Geometry> for GeometryDrawView {
    fn from(geometry: &Geometry) -> Self {
        let draw = geometry.draw;
        Self {
            event: geometry.event,
            label: geometry.label.clone(),
            indexed: geometry.indexed,
            indirect: geometry.indirect,
            sub: draw.sub,
            subdraws: geometry.draws,
            elements: draw.elements(),
            instances: draw.instance_count,
            instance: geometry.instance,
            first_instance: draw.first_instance,
            first_element: if geometry.indexed {
                draw.first_index
            } else {
                draw.first_vertex
            },
            vertex_offset: draw.vertex_offset,
            columns: geometry
                .columns
                .iter()
                .map(GeometryColumnView::from_column)
                .collect(),
            rows: geometry
                .rows
                .iter()
                .map(|row| GeometryRowView {
                    index: row.index,
                    vertex: row.vertex,
                    restart: row.restart,
                    values: row.values.clone(),
                })
                .collect(),
            shown: geometry.rows.len(),
            skipped: geometry.skipped,
            analysis: GeometryAnalysisView::from(&geometry.analysis),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GeometryDrawListView {
    pub event: u32,
    pub label: String,
    pub indexed: bool,
    pub indirect: bool,
    pub draws: Vec<GeometryDrawParametersView>,
}

impl From<&DrawList> for GeometryDrawListView {
    fn from(list: &DrawList) -> Self {
        Self {
            event: list.event,
            label: list.label.clone(),
            indexed: list.indexed,
            indirect: list.indirect,
            draws: list.draws.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshVertexView {
    pub vertex: u32,
    pub values: Vec<[f64; 4]>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshPrimitiveView {
    pub primitive: u32,
    pub indices: Vec<u32>,
    pub values: Vec<[f64; 4]>,
    pub culled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshletView {
    pub meshlet: u64,
    pub vertex_count: u32,
    pub primitive_count: u32,
    pub vertices: Vec<MeshVertexView>,
    pub primitives: Vec<MeshPrimitiveView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshColumnAnalysisView {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    pub components: u8,
    pub finite: u64,
    pub non_finite: u64,
    pub min: [Option<f64>; 4],
    pub max: [Option<f64>; 4],
    pub mean: [Option<f64>; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshAnalysisView {
    pub topology: Option<String>,
    pub meshlets: u64,
    pub vertices: u64,
    pub primitives: u64,
    pub degenerate: u64,
    pub culled: u64,
    pub non_finite_vertices: u64,
    pub columns: Vec<MeshColumnAnalysisView>,
}

impl From<&godray_vulkan::frame::meshgeom::MeshAnalysis> for MeshAnalysisView {
    fn from(value: &godray_vulkan::frame::meshgeom::MeshAnalysis) -> Self {
        Self {
            topology: value.topology.map(str::to_owned),
            meshlets: value.meshlets,
            vertices: value.vertices,
            primitives: value.primitives,
            degenerate: value.degenerate,
            culled: value.culled,
            non_finite_vertices: value.non_finite_vertices,
            columns: value
                .columns
                .iter()
                .map(|column| MeshColumnAnalysisView {
                    name: column.name.clone(),
                    location: column.location,
                    builtin: column.built_in.clone(),
                    components: column.components,
                    finite: column.finite,
                    non_finite: column.non_finite,
                    min: column.min,
                    max: column.max,
                    mean: column.mean,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshGeometryView {
    pub event: u32,
    pub analysis: MeshAnalysisView,
    pub meshlets: Vec<MeshletView>,
    pub vertex_columns: Vec<GeometryColumnView>,
    pub primitive_columns: Vec<GeometryColumnView>,
}

impl From<&godray_vulkan::frame::meshgeom::MeshGeometry> for MeshGeometryView {
    fn from(geometry: &godray_vulkan::frame::meshgeom::MeshGeometry) -> Self {
        Self {
            event: geometry.event,
            analysis: MeshAnalysisView::from(&geometry.analysis()),
            meshlets: geometry
                .meshlets
                .iter()
                .map(|meshlet| MeshletView {
                    meshlet: meshlet.meshlet,
                    vertex_count: meshlet.vertex_count,
                    primitive_count: meshlet.primitive_count,
                    vertices: meshlet
                        .vertices
                        .iter()
                        .map(|vertex| MeshVertexView {
                            vertex: vertex.vertex,
                            values: vertex.values.clone(),
                        })
                        .collect(),
                    primitives: meshlet
                        .primitives
                        .iter()
                        .map(|primitive| MeshPrimitiveView {
                            primitive: primitive.primitive,
                            indices: primitive.indices.clone(),
                            values: primitive.values.clone(),
                            culled: primitive.culled,
                        })
                        .collect(),
                })
                .collect(),
            vertex_columns: geometry
                .vertex_columns
                .iter()
                .map(GeometryColumnView::from_mesh)
                .collect(),
            primitive_columns: geometry
                .primitive_columns
                .iter()
                .map(GeometryColumnView::from_mesh)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TessellationGeometryView {
    pub event: u32,
    pub patches: usize,
    pub records: usize,
    pub columns: Vec<GeometryColumnView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct GeometryExportView {
    pub path: String,
    pub bytes: u64,
    pub vertices: usize,
    pub primitives: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instances: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meshlets: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patches: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_points: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmatched_lattice: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invocations: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emits: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draws: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GeometryView {
    pub event: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draw: Option<GeometryDrawView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draw_list: Option<GeometryDrawListView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub geometries: Vec<GeometryDrawView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh: Option<MeshGeometryView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tessellation: Option<TessellationGeometryView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export: Option<GeometryExportView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<GeometryStageView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<ValidationView>,
}

impl GeometryView {
    pub fn draw(geometry: &Geometry) -> Self {
        Self {
            event: geometry.event,
            draw: Some(geometry.into()),
            ..Self::default()
        }
    }

    pub fn draw_list(list: &DrawList, geometries: Vec<GeometryDrawView>) -> Self {
        Self {
            event: list.event,
            draw_list: Some(list.into()),
            geometries,
            ..Self::default()
        }
    }

    pub fn mesh(event: u32, geometry: &godray_vulkan::frame::meshgeom::MeshGeometry) -> Self {
        let mut mesh = MeshGeometryView::from(geometry);
        mesh.event = event;
        Self {
            event,
            mesh: Some(mesh),
            ..Self::default()
        }
    }

    pub fn tessellation(
        event: u32,
        patches: usize,
        records: usize,
        columns: Vec<GeometryColumnView>,
    ) -> Self {
        Self {
            event,
            tessellation: Some(TessellationGeometryView {
                event,
                patches,
                records,
                columns,
            }),
            ..Self::default()
        }
    }

    pub fn export(event: u32, export: GeometryExportView) -> Self {
        Self {
            event,
            export: Some(export),
            ..Self::default()
        }
    }

    pub fn with_validation(mut self, validation: Option<ValidationView>) -> Self {
        self.validation = validation;
        self
    }

    pub fn with_stages(mut self, stages: Vec<GeometryStageView>) -> Self {
        self.stages = stages;
        self
    }
}
