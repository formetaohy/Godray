use std::collections::HashMap;

use godray_direct3d::file::Capture;
use godray_model::direct3d as md;
use godray_shader::reflect::ShaderStage;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum StageKind {
    Vertex,
    Hull,
    Domain,
    Geometry,
    Pixel,
    Compute,
    Task,
    Mesh,
    Library,
}

impl StageKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Vertex => "vs",
            Self::Hull => "hs",
            Self::Domain => "ds",
            Self::Geometry => "gs",
            Self::Pixel => "ps",
            Self::Compute => "cs",
            Self::Task => "as",
            Self::Mesh => "ms",
            Self::Library => "library",
        }
    }

    pub(crate) fn shader_stage(self) -> Option<ShaderStage> {
        Some(match self {
            Self::Vertex => ShaderStage::Vertex,
            Self::Hull => ShaderStage::TessellationControl,
            Self::Domain => ShaderStage::TessellationEvaluation,
            Self::Geometry => ShaderStage::Geometry,
            Self::Pixel => ShaderStage::Fragment,
            Self::Compute => ShaderStage::Compute,
            Self::Task => ShaderStage::Task,
            Self::Mesh => ShaderStage::Mesh,
            Self::Library => return None,
        })
    }
}

pub(crate) struct ShaderModule<'a> {
    pub(crate) owner: String,
    pub(crate) stage: StageKind,
    pub(crate) file_stem: String,
    pub(crate) label: String,
    pub(crate) labels: Vec<String>,
    pub(crate) bytes: &'a [u8],
    pub(crate) detail: String,
}

impl ShaderModule<'_> {
    pub(crate) fn matches_filter(&self, filter: &str) -> bool {
        self.labels
            .iter()
            .any(|label| crate::reflection::matches_filter(label, filter))
    }
}

fn push<'a>(
    modules: &mut Vec<ShaderModule<'a>>,
    seen: &mut HashMap<(StageKind, &'a [u8]), Vec<usize>>,
    owner: &str,
    stage: StageKind,
    file_stem: String,
    label: String,
    bytes: &'a [u8],
    detail: String,
) {
    if bytes.is_empty() {
        return;
    }
    let bucket = seen.entry((stage, bytes)).or_default();
    if let Some(&index) = bucket
        .iter()
        .find(|&&index| modules[index].detail == detail)
    {
        modules[index].labels.push(label);
        return;
    }
    bucket.push(modules.len());
    modules.push(ShaderModule {
        owner: owner.to_owned(),
        stage,
        file_stem,
        label: label.clone(),
        labels: vec![label],
        bytes,
        detail,
    });
}

fn pipeline_shader<'a>(
    modules: &mut Vec<ShaderModule<'a>>,
    seen: &mut HashMap<(StageKind, &'a [u8]), Vec<usize>>,
    owner: &str,
    stage: StageKind,
    bytes: &'a [u8],
) {
    let label = format!("{owner}:{}", stage.name());
    let file_stem = format!("{}-{}", owner.replace(':', "-"), stage.name());
    push(
        modules,
        seen,
        owner,
        stage,
        file_stem,
        label,
        bytes,
        "-".to_owned(),
    );
}

pub(crate) fn modules(capture: &Capture) -> Vec<ShaderModule<'_>> {
    let mut modules = Vec::new();
    let mut seen = HashMap::new();
    for (id, pipeline) in &capture.pipelines {
        let owner = format!("pipeline:{}", id.raw());
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                pipeline_shader(
                    &mut modules,
                    &mut seen,
                    &owner,
                    StageKind::Vertex,
                    &graphics.vs,
                );
                pipeline_shader(
                    &mut modules,
                    &mut seen,
                    &owner,
                    StageKind::Hull,
                    &graphics.hs,
                );
                pipeline_shader(
                    &mut modules,
                    &mut seen,
                    &owner,
                    StageKind::Domain,
                    &graphics.ds,
                );
                pipeline_shader(
                    &mut modules,
                    &mut seen,
                    &owner,
                    StageKind::Geometry,
                    &graphics.gs,
                );
                pipeline_shader(
                    &mut modules,
                    &mut seen,
                    &owner,
                    StageKind::Pixel,
                    &graphics.ps,
                );
            }
            md::PipelineDesc::Compute(compute) => {
                pipeline_shader(
                    &mut modules,
                    &mut seen,
                    &owner,
                    StageKind::Compute,
                    &compute.cs,
                );
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::VertexShader(bytes) => pipeline_shader(
                            &mut modules,
                            &mut seen,
                            &owner,
                            StageKind::Vertex,
                            bytes,
                        ),
                        md::PipelineSubobject::PixelShader(bytes) => pipeline_shader(
                            &mut modules,
                            &mut seen,
                            &owner,
                            StageKind::Pixel,
                            bytes,
                        ),
                        md::PipelineSubobject::DomainShader(bytes) => pipeline_shader(
                            &mut modules,
                            &mut seen,
                            &owner,
                            StageKind::Domain,
                            bytes,
                        ),
                        md::PipelineSubobject::HullShader(bytes) => {
                            pipeline_shader(&mut modules, &mut seen, &owner, StageKind::Hull, bytes)
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => pipeline_shader(
                            &mut modules,
                            &mut seen,
                            &owner,
                            StageKind::Geometry,
                            bytes,
                        ),
                        md::PipelineSubobject::ComputeShader(bytes) => pipeline_shader(
                            &mut modules,
                            &mut seen,
                            &owner,
                            StageKind::Compute,
                            bytes,
                        ),
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            pipeline_shader(&mut modules, &mut seen, &owner, StageKind::Task, bytes)
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            pipeline_shader(&mut modules, &mut seen, &owner, StageKind::Mesh, bytes)
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    for (id, state_object) in &capture.state_objects {
        let owner = format!("state:{}", id.raw());
        let mut library_index = 0usize;
        for subobject in &state_object.desc.subobjects {
            if let md::StateSubobject::DxilLibrary { library, exports } = subobject
                && !library.is_empty()
            {
                let detail = if exports.is_empty() {
                    "-".to_owned()
                } else {
                    exports
                        .iter()
                        .map(|export| export.name.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let label = format!("{}:library:{library_index}", owner);
                let file_stem = format!("state-{}-library-{library_index}", id.raw());
                push(
                    &mut modules,
                    &mut seen,
                    &owner,
                    StageKind::Library,
                    file_stem,
                    label,
                    library,
                    detail,
                );
                library_index += 1;
            }
        }
    }
    modules
}
