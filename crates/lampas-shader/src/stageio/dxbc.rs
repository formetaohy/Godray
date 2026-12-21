use super::{StageColumn, StageIo, vector_format};
use crate::error::Result;
use crate::interface::ScalarKind;
use crate::reflect::ShaderStage;

fn parameter_builtin(system_value: u32) -> Option<String> {
    Some(
        match system_value {
            1 => "Position",
            2 => "ClipDistance",
            3 => "CullDistance",
            4 => "Layer",
            5 => "ViewportIndex",
            6 => "VertexId",
            7 => "PrimitiveId",
            8 => "InstanceId",
            9 => "IsFrontFace",
            10 => "SampleIndex",
            11 => "FinalQuadEdgeTessFactor",
            12 => "FinalQuadInteriorTessFactor",
            13 => "FinalTriangleEdgeTessFactor",
            14 => "FinalTriangleInteriorTessFactor",
            65 => "Depth",
            66 => "Coverage",
            67 => "DepthGreaterEqual",
            68 => "DepthLessEqual",
            _ => return None,
        }
        .to_owned(),
    )
}

fn component_scalar(kind: crate::dxbc::signature::ComponentKind) -> (ScalarKind, u32) {
    match kind {
        crate::dxbc::signature::ComponentKind::UnsignedInt => (ScalarKind::UnsignedInt, 32),
        crate::dxbc::signature::ComponentKind::SignedInt => (ScalarKind::SignedInt, 32),
        crate::dxbc::signature::ComponentKind::Float => (ScalarKind::Float, 32),
    }
}

pub(crate) fn columns(
    code: &[u8],
    fourcc: &[&[u8; 4]],
    output: bool,
) -> Result<Option<Vec<StageColumn>>> {
    let mut signature = None;
    for candidate in fourcc {
        if let Some(chunk) = crate::dxbc::signature::signature_chunk(code, candidate) {
            signature = Some(crate::dxbc::signature::parse_signature(chunk)?);
            break;
        }
    }
    let Some(signature) = signature else {
        return Ok(None);
    };
    let mut columns = Vec::new();
    for parameter in &signature.parameter {
        let mask = if output
            && parameter.written_mask != 0
            && parameter.written_mask & !parameter.mask == 0
        {
            parameter.written_mask
        } else {
            parameter.mask
        };
        if mask == 0 {
            continue;
        }
        let components = mask.count_ones() as u8;
        let (kind, width) = component_scalar(parameter.component);
        let builtin = parameter_builtin(parameter.system_value);
        let semantic = format!("{}{}", parameter.semantic, parameter.index);
        let name = parameter.semantic.clone();
        StageColumn::push(
            &mut columns,
            StageColumn {
                name,
                semantic: Some(semantic),
                location: if builtin.is_some() {
                    None
                } else {
                    Some(parameter.index)
                },
                component: None,
                format: vector_format(kind, width, u32::from(components)),
                builtin,
                components,
                array: None,
                patch: false,
                per_primitive: false,
                flat: false,
                no_perspective: false,
                centroid: false,
                sample: false,
                interpolation_known: false,
            },
        )?;
    }
    Ok(Some(columns))
}

pub fn dxbc(code: &[u8]) -> Result<StageIo> {
    let inputs = columns(code, &[b"ISG1", b"ISGN"], false)?.unwrap_or_default();
    let outputs = columns(code, &[b"OSG5", b"OSG1", b"OSGN"], true)?.unwrap_or_default();
    Ok(StageIo { inputs, outputs })
}

pub(super) fn fallback(code: &[u8], stage: ShaderStage) -> Result<StageIo> {
    let mut inputs = columns(code, &[b"ISG1", b"ISGN"], false)?.unwrap_or_default();
    let mut outputs = columns(code, &[b"OSG5", b"OSG1", b"OSGN"], true)?.unwrap_or_default();
    let patch = columns(code, &[b"PSG1", b"PSGN"], true)?;
    if let Some(mut patch) = patch {
        for column in &mut patch {
            column.patch = true;
        }
        match stage {
            ShaderStage::TessellationControl => outputs.extend(patch),
            ShaderStage::TessellationEvaluation => inputs.extend(patch),
            ShaderStage::Mesh => {
                for column in &mut patch {
                    column.patch = false;
                    column.per_primitive = true;
                }
                outputs.extend(patch);
            }
            _ => {}
        }
    }
    Ok(StageIo { inputs, outputs })
}
