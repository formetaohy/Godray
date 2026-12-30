use super::{StageColumn, StageIo, vector_format};
use crate::dxil::rdat::{RuntimeData, SignatureElement, StageExtension};
use crate::dxil::reflect::parse_runtime_data;
use crate::error::Result;
use crate::reflect::ShaderStage;

fn extension_stage(extension: &StageExtension) -> Option<ShaderStage> {
    Some(match extension {
        StageExtension::Vertex(_) => ShaderStage::Vertex,
        StageExtension::Pixel(_) => ShaderStage::Fragment,
        StageExtension::Hull(_) => ShaderStage::TessellationControl,
        StageExtension::Domain(_) => ShaderStage::TessellationEvaluation,
        StageExtension::Geometry(_) => ShaderStage::Geometry,
        StageExtension::Compute(_) => ShaderStage::Compute,
        StageExtension::Mesh(_) => ShaderStage::Mesh,
        StageExtension::Amplification(_) => ShaderStage::Task,
        StageExtension::Node(_) => ShaderStage::Node,
        StageExtension::RawShaderRef(_) => return None,
    })
}

fn semantic_builtin(kind: u8) -> Option<String> {
    Some(
        match kind {
            crate::dxil::signature::SEMANTIC_KIND_VERTEX_ID => "VertexId",
            crate::dxil::signature::SEMANTIC_KIND_INSTANCE_ID => "InstanceId",
            crate::dxil::signature::SEMANTIC_KIND_POSITION => "Position",
            crate::dxil::signature::SEMANTIC_KIND_RENDER_TARGET_ARRAY_INDEX => "Layer",
            crate::dxil::signature::SEMANTIC_KIND_VIEWPORT_ARRAY_INDEX => "ViewportIndex",
            crate::dxil::signature::SEMANTIC_KIND_CLIP_DISTANCE => "ClipDistance",
            crate::dxil::signature::SEMANTIC_KIND_CULL_DISTANCE => "CullDistance",
            crate::dxil::signature::SEMANTIC_KIND_OUTPUT_CONTROL_POINT_ID => "OutputControlPointId",
            crate::dxil::signature::SEMANTIC_KIND_DOMAIN_LOCATION => "DomainLocation",
            crate::dxil::signature::SEMANTIC_KIND_PRIMITIVE_ID => "PrimitiveId",
            crate::dxil::signature::SEMANTIC_KIND_GS_INSTANCE_ID => "GsInstanceId",
            crate::dxil::signature::SEMANTIC_KIND_SAMPLE_INDEX => "SampleIndex",
            crate::dxil::signature::SEMANTIC_KIND_IS_FRONT_FACE => "IsFrontFace",
            crate::dxil::signature::SEMANTIC_KIND_COVERAGE => "Coverage",
            crate::dxil::signature::SEMANTIC_KIND_TARGET => "Target",
            crate::dxil::signature::SEMANTIC_KIND_DEPTH
            | crate::dxil::signature::SEMANTIC_KIND_DEPTH_LESS_EQUAL
            | crate::dxil::signature::SEMANTIC_KIND_DEPTH_GREATER_EQUAL => "Depth",
            _ => return None,
        }
        .to_owned(),
    )
}

fn push_elements(
    target: &mut Vec<StageColumn>,
    elements: &[SignatureElement],
    per_primitive: bool,
    patch: bool,
    input: bool,
    usage_masks: bool,
) -> Result<()> {
    for element in elements {
        let scalar = crate::dxil::signature::component_scalar(element.component_type)?;
        let count = u32::from(element.columns.max(1));
        let declared = ((1u32 << count.min(4)) - 1) << element.start_column;
        let used = !input
            || !usage_masks
            || ((u32::from(element.usage_mask) << element.start_column) & declared) != 0
            || element.dynamic_index_mask != 0;
        let builtin = semantic_builtin(element.semantic_kind);
        let indices: Vec<u32> = if element.semantic_indices.is_empty() {
            vec![0]
        } else {
            element.semantic_indices.clone()
        };
        for index in indices {
            let semantic = format!("{}{}", element.semantic_name, index);
            let name = if element.semantic_name.is_empty() {
                builtin.clone().unwrap_or_else(|| "attribute".to_owned())
            } else {
                element.semantic_name.clone()
            };
            StageColumn::push(
                target,
                StageColumn {
                    name,
                    semantic: Some(semantic),
                    location: if builtin.is_some() { None } else { Some(index) },
                    component: (element.start_column != 0)
                        .then_some(u32::from(element.start_column)),
                    format: vector_format(scalar.kind, scalar.width, count),
                    builtin: builtin.clone(),
                    components: count.min(4) as u8,
                    array: None,
                    patch,
                    per_primitive,
                    flat: false,
                    no_perspective: false,
                    centroid: false,
                    sample: false,
                    interpolation_known: false,
                    used,
                },
            )?;
        }
    }
    Ok(())
}

fn has_usage_masks(elements: &[SignatureElement]) -> bool {
    elements
        .iter()
        .any(|element| element.usage_mask != 0 || element.dynamic_index_mask != 0)
}

fn io_from_extension(extension: &StageExtension) -> Result<StageIo> {
    let mut io = StageIo::default();
    match extension {
        StageExtension::Vertex(info) => {
            push_elements(
                &mut io.inputs,
                &info.input,
                false,
                false,
                true,
                has_usage_masks(&info.input),
            )?;
            push_elements(&mut io.outputs, &info.output, false, false, false, false)?;
        }
        StageExtension::Pixel(info) => {
            push_elements(
                &mut io.inputs,
                &info.input,
                false,
                false,
                true,
                has_usage_masks(&info.input),
            )?;
            push_elements(&mut io.outputs, &info.output, false, false, false, false)?;
        }
        StageExtension::Hull(info) => {
            push_elements(
                &mut io.inputs,
                &info.input,
                false,
                false,
                true,
                has_usage_masks(&info.input),
            )?;
            push_elements(&mut io.outputs, &info.output, false, false, false, false)?;
            push_elements(
                &mut io.outputs,
                &info.patch_constant_output,
                false,
                true,
                false,
                false,
            )?;
        }
        StageExtension::Domain(info) => {
            push_elements(
                &mut io.inputs,
                &info.input,
                false,
                false,
                true,
                has_usage_masks(&info.input),
            )?;
            push_elements(
                &mut io.inputs,
                &info.patch_constant_input,
                false,
                true,
                true,
                has_usage_masks(&info.patch_constant_input),
            )?;
            push_elements(&mut io.outputs, &info.output, false, false, false, false)?;
        }
        StageExtension::Geometry(info) => {
            push_elements(
                &mut io.inputs,
                &info.input,
                false,
                false,
                true,
                has_usage_masks(&info.input),
            )?;
            push_elements(&mut io.outputs, &info.output, false, false, false, false)?;
        }
        StageExtension::Mesh(info) => {
            push_elements(&mut io.outputs, &info.output, false, false, false, false)?;
            push_elements(
                &mut io.outputs,
                &info.primitive_output,
                true,
                false,
                false,
                false,
            )?;
        }
        StageExtension::Compute(_)
        | StageExtension::Amplification(_)
        | StageExtension::Node(_)
        | StageExtension::RawShaderRef(_) => {}
    }
    Ok(io)
}

fn select_io(
    data: &RuntimeData,
    stage: ShaderStage,
    entry: Option<&str>,
) -> Result<Option<StageIo>> {
    let mut fallback = None::<StageIo>;
    for function in &data.functions {
        let Some(extension) = &function.extension else {
            continue;
        };
        if extension_stage(extension) != Some(stage) {
            continue;
        }
        if let Some(entry) = entry
            && !entry.is_empty()
            && function.name != entry
            && function.unmangled_name != entry
        {
            continue;
        }
        let io = io_from_extension(extension)?;
        if !io.inputs.is_empty() || !io.outputs.is_empty() {
            return Ok(Some(io));
        }
        fallback.get_or_insert(io);
    }
    Ok(fallback)
}

fn dxil_entry(code: &[u8], stage: ShaderStage, entry: Option<&str>) -> Result<StageIo> {
    let Some(data) = parse_runtime_data(code)? else {
        return super::dxbc::fallback(code, stage);
    };
    if let Some(io) = select_io(&data, stage, entry)? {
        return Ok(io);
    }
    if crate::dxil::is_dxil_container(code) {
        return super::dxbc::fallback(code, stage);
    }
    super::dxbc(code)
}

pub fn dxil(code: &[u8], stage: ShaderStage) -> Result<StageIo> {
    dxil_entry(code, stage, None)
}

pub(super) fn dxil_with_entry(
    code: &[u8],
    stage: ShaderStage,
    entry: Option<&str>,
) -> Result<StageIo> {
    dxil_entry(code, stage, entry)
}
