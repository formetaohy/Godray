use std::collections::{HashMap, HashSet};

use rspirv::dr::Operand;
use rspirv::spirv::{BuiltIn, Decoration, ExecutionModel, Op, StorageClass};

use super::{StageColumn, StageIo, stage_label, vector_format};
use crate::error::{Error, Result};
use crate::interface::{ScalarKind, ShapeSolver, TypeShape};
use crate::reflect::ShaderStage;
use crate::rewrite::{ConstantIndex, DecorationIndex, TypeIndex, TypeNode, load_analysis_module};

#[derive(Clone, Copy, Default)]
struct Flags {
    patch: bool,
    per_primitive: bool,
    flat: bool,
    no_perspective: bool,
    centroid: bool,
    sample: bool,
}

struct Context<'a> {
    types: &'a TypeIndex,
    decorations: &'a DecorationIndex,
    member_names: &'a HashMap<(u32, u32), String>,
}

fn model_stage(model: ExecutionModel) -> ShaderStage {
    match model {
        ExecutionModel::Vertex => ShaderStage::Vertex,
        ExecutionModel::TessellationControl => ShaderStage::TessellationControl,
        ExecutionModel::TessellationEvaluation => ShaderStage::TessellationEvaluation,
        ExecutionModel::Geometry => ShaderStage::Geometry,
        ExecutionModel::Fragment => ShaderStage::Fragment,
        ExecutionModel::GLCompute | ExecutionModel::Kernel => ShaderStage::Compute,
        ExecutionModel::TaskNV | ExecutionModel::TaskEXT => ShaderStage::Task,
        ExecutionModel::MeshNV | ExecutionModel::MeshEXT => ShaderStage::Mesh,
        ExecutionModel::RayGenerationKHR => ShaderStage::RayGeneration,
        ExecutionModel::IntersectionKHR => ShaderStage::Intersection,
        ExecutionModel::AnyHitKHR => ShaderStage::AnyHit,
        ExecutionModel::ClosestHitKHR => ShaderStage::ClosestHit,
        ExecutionModel::MissKHR => ShaderStage::Miss,
        ExecutionModel::CallableKHR => ShaderStage::Callable,
    }
}

fn raw_builtin_name(builtin: BuiltIn) -> String {
    format!("{builtin:?}")
}

#[allow(clippy::too_many_arguments)]
fn emit_columns(
    columns: &mut Vec<StageColumn>,
    solver: &mut ShapeSolver<'_>,
    context: &Context<'_>,
    type_id: u32,
    name: &str,
    location: Option<u32>,
    component: Option<u32>,
    builtin: Option<String>,
    flags: Flags,
    array: Option<u32>,
) -> Result<()> {
    let Some(node) = context.types.node(type_id).cloned() else {
        return Err(Error::UnmirrorableType { type_id });
    };
    match node {
        TypeNode::Array { element, length } => {
            let length = solver
                .constants
                .u32(length)
                .ok_or(Error::UnknownArrayLength { length })?;
            let combined = array.unwrap_or(1).saturating_mul(length.max(1));
            emit_columns(
                columns,
                solver,
                context,
                element,
                name,
                location,
                component,
                builtin,
                flags,
                Some(combined).filter(|length| *length > 1),
            )
        }
        TypeNode::Struct { members } => {
            for (index, member_type) in members.iter().copied().enumerate() {
                let member_index = index as u32;
                let member_builtin = context
                    .decorations
                    .member_built_in(type_id, member_index)
                    .map(raw_builtin_name)
                    .or_else(|| builtin.clone());
                let member_name = context
                    .member_names
                    .get(&(type_id, member_index))
                    .cloned()
                    .unwrap_or_else(|| {
                        member_builtin
                            .clone()
                            .unwrap_or_else(|| format!("{name}[{index}]"))
                    });
                let full_name = if name.is_empty() {
                    member_name
                } else {
                    format!("{name}.{member_name}")
                };
                let member_location = context
                    .decorations
                    .member_lit(type_id, member_index, Decoration::Location)
                    .or(location);
                let member_component = context
                    .decorations
                    .member_lit(type_id, member_index, Decoration::Component)
                    .or(component);
                let member_flags = Flags {
                    patch: flags.patch
                        || context
                            .decorations
                            .member_has(type_id, member_index, Decoration::Patch),
                    per_primitive: flags.per_primitive
                        || context.decorations.member_has(
                            type_id,
                            member_index,
                            Decoration::PerPrimitiveEXT,
                        ),
                    flat: flags.flat
                        || context
                            .decorations
                            .member_has(type_id, member_index, Decoration::Flat),
                    no_perspective: flags.no_perspective
                        || context.decorations.member_has(
                            type_id,
                            member_index,
                            Decoration::NoPerspective,
                        ),
                    centroid: flags.centroid
                        || context.decorations.member_has(
                            type_id,
                            member_index,
                            Decoration::Centroid,
                        ),
                    sample: flags.sample
                        || context.decorations.member_has(
                            type_id,
                            member_index,
                            Decoration::Sample,
                        ),
                };
                emit_columns(
                    columns,
                    solver,
                    context,
                    member_type,
                    &full_name,
                    member_location,
                    member_component,
                    member_builtin,
                    member_flags,
                    array,
                )?;
            }
            Ok(())
        }
        _ => {
            let shape = solver.shape(type_id)?;
            let (format, components) = match shape {
                TypeShape::Scalar(scalar) => (vector_format(scalar.kind, scalar.width, 1), 1),
                TypeShape::Vector { scalar, count } => (
                    vector_format(scalar.kind, scalar.width, count),
                    count.min(4) as u8,
                ),
                TypeShape::Matrix {
                    scalar,
                    column_count,
                    row_count,
                    ..
                } => (
                    format!(
                        "{}{}x{}",
                        scalar_label(scalar.kind, scalar.width),
                        column_count,
                        row_count
                    ),
                    row_count.max(column_count).min(4) as u8,
                ),
                TypeShape::Array { .. } | TypeShape::Struct { .. } => {
                    return Err(Error::UnmirrorableType { type_id });
                }
            };
            let display_name = if name.is_empty() {
                builtin
                    .clone()
                    .or_else(|| location.map(|value| format!("location{value}")))
                    .unwrap_or_else(|| format!("var{type_id}"))
            } else {
                name.to_owned()
            };
            StageColumn::push(
                columns,
                StageColumn {
                    name: display_name,
                    semantic: None,
                    location: if builtin.is_some() { None } else { location },
                    component,
                    format,
                    builtin,
                    components,
                    array,
                    patch: flags.patch,
                    per_primitive: flags.per_primitive,
                    flat: flags.flat,
                    no_perspective: flags.no_perspective,
                    centroid: flags.centroid,
                    sample: flags.sample,
                    interpolation_known: true,
                },
            )
        }
    }
}

fn scalar_label(kind: ScalarKind, width: u32) -> &'static str {
    match (kind, width) {
        (ScalarKind::Float, 16) => "half",
        (ScalarKind::Float, 64) => "double",
        (ScalarKind::Float, _) => "float",
        (ScalarKind::SignedInt, 8) => "int8",
        (ScalarKind::SignedInt, 16) => "int16",
        (ScalarKind::SignedInt, 64) => "int64",
        (ScalarKind::SignedInt, _) => "int",
        (ScalarKind::UnsignedInt, 8) => "uint8",
        (ScalarKind::UnsignedInt, 16) => "uint16",
        (ScalarKind::UnsignedInt, 64) => "uint64",
        (ScalarKind::UnsignedInt, _) => "uint",
        (ScalarKind::Bool, _) => "bool",
        (ScalarKind::BFloat16, _) => "bfloat16",
        (ScalarKind::Float8E4M3, _) => "float8_e4m3",
        (ScalarKind::Float8E5M2, _) => "float8_e5m2",
        (ScalarKind::Float6E2M3, _) => "float6_e2m3",
        (ScalarKind::Float6E3M2, _) => "float6_e3m2",
        (ScalarKind::Float4E2M1, _) => "float4_e2m1",
        (ScalarKind::Float8E8M0, _) => "float8_e8m0",
        (ScalarKind::MxInt8, _) => "mxint8",
    }
}

pub fn spirv(words: &[u32], stage: ShaderStage, entry_point: Option<&str>) -> Result<StageIo> {
    let analysis = load_analysis_module(words)?;
    let types = analysis.type_index();
    let module = analysis.module;
    let mut entries = Vec::new();
    for instruction in &module.entry_points {
        let [
            Operand::ExecutionModel(model),
            Operand::IdRef(function),
            Operand::LiteralString(name),
            rest @ ..,
        ] = instruction.operands.as_slice()
        else {
            continue;
        };
        let entry_stage = model_stage(*model);
        if entry_stage != stage {
            continue;
        }
        if let Some(wanted) = entry_point
            && !wanted.is_empty()
            && wanted != name
        {
            continue;
        }
        let interface: HashSet<u32> = rest
            .iter()
            .filter_map(|operand| {
                if let Operand::IdRef(id) = operand {
                    Some(*id)
                } else {
                    None
                }
            })
            .collect();
        entries.push((*function, interface));
    }
    let Some((_function, interface)) = entries.into_iter().next() else {
        return Err(Error::NoStageEntry {
            stage: stage_label(stage),
        });
    };
    let decorations = DecorationIndex::collect(&module);
    let constants = ConstantIndex::collect(&module, &decorations);
    let mut solver = ShapeSolver {
        types: &types,
        decorations: &decorations,
        constants: &constants,
        depth: 0,
    };
    let mut names = HashMap::new();
    let mut member_names = HashMap::new();
    for instruction in &module.debug_names {
        match instruction.operands.as_slice() {
            [Operand::IdRef(target), Operand::LiteralString(name)]
                if instruction.class.opcode == Op::Name =>
            {
                names.insert(*target, name.clone());
            }
            [
                Operand::IdRef(structure),
                Operand::LiteralBit32(member),
                Operand::LiteralString(name),
            ] if instruction.class.opcode == Op::MemberName => {
                member_names.insert((*structure, *member), name.clone());
            }
            _ => {}
        }
    }
    let context = Context {
        types: &types,
        decorations: &decorations,
        member_names: &member_names,
    };
    let mut input = Vec::new();
    let mut output = Vec::new();
    for instruction in &module.types_global_values {
        if instruction.class.opcode != Op::Variable {
            continue;
        }
        let Some(result_id) = instruction.result_id else {
            continue;
        };
        let Some(result_type) = instruction.result_type else {
            continue;
        };
        let Some(Operand::StorageClass(storage)) = instruction.operands.first() else {
            continue;
        };
        if !interface.is_empty() && !interface.contains(&result_id) {
            continue;
        }
        let is_payload = *storage == StorageClass::TaskPayloadWorkgroupEXT;
        let target = match storage {
            StorageClass::Input => &mut input,
            StorageClass::Output => &mut output,
            StorageClass::TaskPayloadWorkgroupEXT if stage == ShaderStage::Task => &mut output,
            StorageClass::TaskPayloadWorkgroupEXT if stage == ShaderStage::Mesh => &mut input,
            _ => continue,
        };
        let Some(pointee) = types.pointee(result_type) else {
            continue;
        };
        let builtin = decorations.built_in(result_id).map(raw_builtin_name);
        let location = decorations.lit(result_id, Decoration::Location);
        let component = decorations.lit(result_id, Decoration::Component);
        let flags = Flags {
            patch: decorations.has(result_id, Decoration::Patch),
            per_primitive: decorations.has(result_id, Decoration::PerPrimitiveEXT),
            flat: decorations.has(result_id, Decoration::Flat),
            no_perspective: decorations.has(result_id, Decoration::NoPerspective),
            centroid: decorations.has(result_id, Decoration::Centroid),
            sample: decorations.has(result_id, Decoration::Sample),
        };
        let base_name = if is_payload {
            names
                .get(&result_id)
                .cloned()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "payload".to_owned())
        } else {
            names.get(&result_id).cloned().unwrap_or_default()
        };
        let base_name = if base_name.is_empty()
            && let Some(builtin) = &builtin
        {
            builtin.clone()
        } else {
            base_name
        };
        let mut columns = Vec::new();
        emit_columns(
            &mut columns,
            &mut solver,
            &context,
            pointee,
            &base_name,
            location,
            component,
            builtin,
            flags,
            None,
        )?;
        for column in columns {
            StageColumn::push(target, column)?;
        }
    }
    Ok(StageIo {
        inputs: input,
        outputs: output,
    })
}
