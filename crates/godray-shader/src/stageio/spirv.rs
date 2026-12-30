use std::collections::{HashMap, HashSet};

use rspirv::dr::Operand;
use rspirv::spirv::{BuiltIn, Decoration, Op, StorageClass};

use super::{StageColumn, StageIo, stage_label, vector_format};
use crate::error::{Error, Result};
use crate::interface::{ShapeSolver, TypeShape};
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

fn raw_builtin_name(builtin: BuiltIn) -> String {
    format!("{builtin:?}")
}

fn location_slots(
    context: &Context<'_>,
    solver: &mut ShapeSolver<'_>,
    type_id: u32,
) -> Result<u64> {
    let Some(node) = context.types.node(type_id).cloned() else {
        return Err(Error::UnmirrorableType { type_id });
    };
    let vector_slots = |width: u32, components: u32| -> u64 {
        let units = width.max(32).div_ceil(32);
        (u64::from(components.max(1)) * u64::from(units))
            .div_ceil(4)
            .max(1)
    };
    match node {
        TypeNode::Array { element, length } => {
            let length = solver
                .constants
                .u32(length)
                .ok_or(Error::UnknownArrayLength { length })?;
            Ok(u64::from(length.max(1)) * location_slots(context, solver, element)?)
        }
        TypeNode::Struct { members } => {
            let mut total = 0u64;
            for member in members {
                total = total.saturating_add(location_slots(context, solver, member)?);
            }
            Ok(total)
        }
        _ => {
            let shape = solver.shape(type_id)?;
            let slots = match shape {
                TypeShape::Scalar(_) => 1,
                TypeShape::Vector { scalar, count } => vector_slots(scalar.width, count),
                TypeShape::Matrix {
                    scalar,
                    column_count,
                    row_count,
                    ..
                } => u64::from(column_count.max(1)) * vector_slots(scalar.width, row_count),
                TypeShape::Array { .. } | TypeShape::Struct { .. } => 1,
            };
            Ok(slots.max(1))
        }
    }
}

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
            let mut next_location = location;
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
                    .or(next_location);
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
                next_location = match member_location {
                    Some(base) => {
                        let slots = location_slots(context, solver, member_type)?;
                        Some(base.saturating_add(u32::try_from(slots).unwrap_or(u32::MAX)))
                    }
                    None => None,
                };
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
                        super::scalar_name(scalar.kind, scalar.width),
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
                    used: true,
                },
            )
        }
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
        let entry_stage = ShaderStage::from_execution_model(*model);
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
