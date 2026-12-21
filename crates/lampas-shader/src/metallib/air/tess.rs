use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind as InterfaceScalarKind, ScalarType};
use crate::layout::LayoutType;
use crate::meshout::{LeafKind, OutputLeaf};
use crate::msltess::{
    CAGE_HEADER_BYTES, POSTTES_COUNTER_BYTES, TessCageOutput, TessInstrumentSpec, TessOutput,
};
use crate::trace::TraceStage;
use crate::vsout::VertexSlot;

use super::build::{BodyEditor, Code};
use super::emit::{
    AddedArgument, BufferWriter, append_arguments, binop_add, binop_mul, call_atomic_add,
    choose_buffer_index, declare_atomic_add, ensure_common_constants, extract_element, i32_id,
    metal, old_param_count, prepare_types, validate_stage,
};
use super::interface;
use super::ir::*;

pub struct TessInstrumented {
    pub bitcode: Vec<u8>,
    pub output: TessOutput,
    pub buffer_index: u32,
}

fn align_up(value: u32, align: u32) -> Result<u32> {
    value
        .div_ceil(align.max(1))
        .checked_mul(align.max(1))
        .ok_or(Error::LayoutOverflow)
}

fn scalar_words(scalar: ScalarType) -> u32 {
    if scalar.width > 32 { 2 } else { 1 }
}

fn llvm_size_align(module: &Module, ty: u32, depth: u32) -> Result<(u32, u32)> {
    if depth > 32 {
        return Err(metal("tessellation type nesting is too deep"));
    }
    Ok(match module.types.get(ty as usize) {
        Some(Type::Integer(1) | Type::Integer(8)) => (1, 1),
        Some(Type::Integer(16) | Type::Half | Type::BFloat) => (2, 2),
        Some(Type::Integer(32) | Type::Float) => (4, 4),
        Some(Type::Integer(64) | Type::Double) => (8, 8),
        Some(Type::TypedPointer { .. } | Type::Pointer { .. }) => (8, 8),
        Some(Type::Vector {
            count,
            element,
            scalable: false,
        }) => {
            let (element_size, element_align) = llvm_size_align(module, *element, depth + 1)?;
            let size = element_size
                .checked_mul(*count as u32)
                .ok_or(Error::LayoutOverflow)?;
            let align = size.next_power_of_two().min(16).max(element_align);
            (size, align)
        }
        Some(Type::Array { count, element }) => {
            let (size, align) = llvm_size_align(module, *element, depth + 1)?;
            let total = size
                .checked_mul(*count as u32)
                .ok_or(Error::LayoutOverflow)?;
            (total, align)
        }
        Some(Type::Struct {
            elements, packed, ..
        }) => {
            let mut offset = 0u32;
            let mut max_align = 1u32;
            for element in elements {
                let (size, align) = llvm_size_align(module, *element, depth + 1)?;
                max_align = max_align.max(align);
                if !packed {
                    offset = offset.div_ceil(align) * align;
                }
                offset = offset.checked_add(size).ok_or(Error::LayoutOverflow)?;
            }
            if !packed {
                offset = offset.div_ceil(max_align) * max_align;
            }
            (offset, max_align)
        }
        _ => return Err(metal("tessellation value type is not sized")),
    })
}

fn built_in_of(kind: &str) -> Option<MeshBuiltIn> {
    Some(match kind {
        "air.position" => MeshBuiltIn::Position,
        "air.point_size" => MeshBuiltIn::PointSize,
        "air.clip_distance" => MeshBuiltIn::ClipDistance,
        "air.render_target_array_index" => MeshBuiltIn::Layer,
        "air.viewport_array_index" => MeshBuiltIn::ViewportIndex,
        _ => return None,
    })
}

struct WordLeaf {
    path: Vec<u64>,
    ty: u32,
    scalar: ScalarType,
    components: u32,
    offset: u32,
    layout: Option<LayoutType>,
}

fn flatten_words(
    module: &Module,
    ty: u32,
    path: &mut Vec<u64>,
    offset: &mut u32,
    leaves: &mut Vec<WordLeaf>,
    depth: u32,
) -> Result<()> {
    if depth > 32 {
        return Err(metal("tessellation output type nesting is too deep"));
    }
    if let Some((mut scalar, components)) = super::emit::llvm_scalar(module, ty) {
        if scalar.kind == InterfaceScalarKind::Bool {
            scalar.width = 32;
        }
        let bytes = scalar_words(scalar)
            .checked_mul(4)
            .and_then(|word| word.checked_mul(components))
            .ok_or(Error::LayoutOverflow)?;
        leaves.push(WordLeaf {
            path: path.clone(),
            ty,
            scalar,
            components,
            offset: *offset,
            layout: None,
        });
        *offset = offset.checked_add(bytes).ok_or(Error::LayoutOverflow)?;
        return Ok(());
    }
    match module.types.get(ty as usize) {
        Some(Type::Struct { elements, .. }) => {
            for (index, element) in elements.iter().enumerate() {
                path.push(index as u64);
                flatten_words(module, *element, path, offset, leaves, depth + 1)?;
                path.pop();
            }
            Ok(())
        }
        Some(Type::Array { count, element }) => {
            for index in 0..*count {
                path.push(index);
                flatten_words(module, *element, path, offset, leaves, depth + 1)?;
                path.pop();
            }
            Ok(())
        }
        _ => Err(metal("tessellation output type is not mirrorable")),
    }
}

struct FieldPlan {
    slot: VertexSlot,
    leaves: Vec<WordLeaf>,
}

fn layout_leaf(layout: &LayoutType) -> Option<(ScalarType, u32)> {
    match layout {
        LayoutType::Padded { inner, .. } => layout_leaf(inner),
        LayoutType::Scalar(scalar) => Some((*scalar, 1)),
        LayoutType::Vector { scalar, count } => Some((*scalar, *count)),
        _ => None,
    }
}

fn plan_field(
    module: &Module,
    name: String,
    built_in: Option<MeshBuiltIn>,
    ty: u32,
    variable: u32,
    cursor: &mut u32,
    layout: Option<&LayoutType>,
) -> Result<FieldPlan> {
    let mut leaves = Vec::new();
    let mut inner = 0u32;
    if let Some((scalar, components)) = layout.and_then(layout_leaf) {
        let bytes = scalar_words(scalar)
            .checked_mul(4)
            .and_then(|word| word.checked_mul(components))
            .ok_or(Error::LayoutOverflow)?;
        leaves.push(WordLeaf {
            path: Vec::new(),
            ty,
            scalar,
            components,
            offset: 0,
            layout: layout.cloned(),
        });
        inner = bytes;
    } else {
        flatten_words(module, ty, &mut Vec::new(), &mut inner, &mut leaves, 0)?;
    }
    if leaves.is_empty() {
        return Err(metal("tessellation output field has no mirrorable leaves"));
    }
    let align = leaves
        .iter()
        .map(|leaf| leaf.scalar.size().max(4))
        .max()
        .unwrap_or(4);
    *cursor = align_up(*cursor, align)?;
    let slot_offset = *cursor;
    let mut slot_leaves = Vec::with_capacity(leaves.len());
    for leaf in &leaves {
        let kind = if leaf.components == 1 {
            LeafKind::Scalar(leaf.scalar)
        } else {
            LeafKind::Vector {
                scalar: leaf.scalar,
                count: leaf.components,
            }
        };
        slot_leaves.push(OutputLeaf {
            path: Vec::new(),
            offset: leaf.offset,
            kind,
            member_built_in: None,
        });
    }
    *cursor = slot_offset
        .checked_add(inner)
        .ok_or(Error::LayoutOverflow)?;
    Ok(FieldPlan {
        slot: VertexSlot {
            variable,
            name,
            location: None,
            component: None,
            built_in,
            flat: false,
            offset: slot_offset,
            leaf: slot_leaves,
        },
        leaves,
    })
}

fn extract_value_path(
    module: &Module,
    step: &mut Code,
    value: u32,
    value_ty: u32,
    path: &[u64],
) -> Result<u32> {
    if path.is_empty() {
        return Ok(value);
    }
    let mut ty = value_ty;
    let mut result_ty = value_ty;
    for index in path {
        match module.types.get(ty as usize) {
            Some(Type::Struct { elements, .. }) => {
                result_ty = *elements
                    .get(*index as usize)
                    .ok_or_else(|| metal("tessellation extraction index is out of range"))?;
            }
            Some(Type::Array { element, .. }) => result_ty = *element,
            _ => {
                return Err(metal(
                    "tessellation extraction traverses a non-aggregate type",
                ));
            }
        }
        ty = result_ty;
    }
    Ok(step.extract_value(value, path, result_ty))
}

fn patch_domain_components(domain: &str) -> Result<u32> {
    match domain {
        "quad" => Ok(2),
        "triangle" => Ok(3),
        other => Err(metal(format!(
            "tessellation patch domain {other} is not supported"
        ))),
    }
}

fn field_value_offset(module: &Module, ty: u32, path: &[u64], depth: u32) -> Result<u32> {
    if depth > 32 {
        return Err(metal("tessellation control point nesting is too deep"));
    }
    match module.types.get(ty as usize) {
        Some(Type::Struct {
            elements, packed, ..
        }) => {
            let index = path
                .first()
                .and_then(|value| usize::try_from(*value).ok())
                .ok_or_else(|| metal("tessellation struct path is empty"))?;
            let mut offset = 0u32;
            for (candidate, element) in elements.iter().enumerate() {
                let (size, align) = llvm_size_align(module, *element, depth + 1)?;
                if !packed {
                    offset = offset.div_ceil(align) * align;
                }
                if candidate == index {
                    return if path.len() == 1 {
                        Ok(offset)
                    } else {
                        Ok(offset + field_value_offset(module, *element, &path[1..], depth + 1)?)
                    };
                }
                offset = offset.checked_add(size).ok_or(Error::LayoutOverflow)?;
            }
            Err(metal("tessellation struct field index is out of range"))
        }
        Some(Type::Array { element, .. }) => {
            let index = path
                .first()
                .ok_or_else(|| metal("tessellation array path is empty"))?;
            let (size, _) = llvm_size_align(module, *element, depth + 1)?;
            let offset = u32::try_from(*index)
                .ok()
                .and_then(|index| index.checked_mul(size))
                .ok_or(Error::LayoutOverflow)?;
            if path.len() == 1 {
                Ok(offset)
            } else {
                Ok(offset + field_value_offset(module, *element, &path[1..], depth + 1)?)
            }
        }
        _ if path.is_empty() => Ok(0),
        _ => Err(metal("tessellation path traverses a non-aggregate type")),
    }
}

fn control_point_type(module: &Module, param_ty: u32) -> Result<(u32, u32, Option<u32>)> {
    match module.types.get(param_ty as usize) {
        Some(Type::TypedPointer {
            pointee,
            address_space,
        }) => {
            let element = match module.types.get(*pointee as usize) {
                Some(Type::Array { element, .. }) => *element,
                _ => *pointee,
            };
            Ok((element, *address_space, None))
        }
        Some(Type::Pointer { .. }) => Err(metal(
            "tessellation control point input uses an untyped pointer and cannot be mirrored",
        )),
        Some(Type::Array { element, count }) => Ok((*element, 0, Some(*count as u32))),
        _ => Err(metal(
            "tessellation control point input is not a pointer or array",
        )),
    }
}

pub fn instrument_tess_output(
    bitcode: &[u8],
    function: &str,
    reserved_buffers: &[u32],
    spec: &TessInstrumentSpec,
) -> Result<TessInstrumented> {
    validate_stage(TraceStage::Vertex, "tessellation capture")?;
    if spec.control_points == 0 || spec.control_points > 32 {
        return Err(metal(format!(
            "tessellation draw uses {} control points per patch",
            spec.control_points
        )));
    }
    if spec.patch_count == 0 {
        return Err(metal("tessellation draw uses no patches"));
    }
    let patch_end = spec
        .patch_start
        .checked_add(spec.patch_count)
        .ok_or(Error::LayoutOverflow)?;
    let record_capacity = u32::try_from(spec.max_records)
        .map_err(|_| metal("tessellation record capacity exceeds u32"))?;
    let mut module = super::decode(bitcode)?;
    let parsed = interface::parse(&module);
    let entry = parsed
        .entry(function, Some(crate::reflect::ShaderStage::Vertex))
        .or_else(|| parsed.by_name(function))
        .cloned()
        .ok_or_else(|| {
            metal(format!(
                "Metal library has no entry metadata for function {function}"
            ))
        })?;
    let patch = entry.patch.clone().ok_or_else(|| {
        metal("vertex function has no air.patch metadata; it is not post-tessellation")
    })?;
    let tesscoord_components = patch_domain_components(&patch.domain)?;
    if patch.control_points != 0 && patch.control_points != spec.control_points {
        return Err(metal(format!(
            "post-tessellation vertex function declares {} control points but the draw uses {}",
            patch.control_points, spec.control_points
        )));
    }
    let global_index = entry.global_index;
    let function_ty = module
        .globals
        .get(global_index)
        .and_then(|global| module.types.get(global.type_id as usize))
        .cloned()
        .ok_or_else(|| metal("function type is missing"))?;
    let Type::Function {
        result: return_ty,
        params: function_params,
        ..
    } = function_ty
    else {
        return Err(metal("function type is missing"));
    };
    let (return_fields, return_is_struct) = match module.types.get(return_ty as usize) {
        Some(Type::Struct { elements, .. }) if elements.len() == entry.outputs.len() => {
            (elements.clone(), true)
        }
        Some(Type::Struct { .. }) => {
            return Err(metal(
                "post-tessellation vertex return fields do not match entry output metadata",
            ));
        }
        _ if entry.outputs.len() == 1 => (vec![return_ty], false),
        _ => {
            return Err(metal(
                "post-tessellation vertex outputs do not match entry output metadata",
            ));
        }
    };
    let patch_param = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.patch_id");
    let position_param = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.position_in_patch");
    let instance_param = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.instance_id");
    if let Some(position) = position_param {
        let components = match function_params
            .get(position.param_index as usize)
            .and_then(|ty| module.types.get(*ty as usize))
        {
            Some(Type::Vector { count, .. }) => *count as u32,
            _ => 1,
        };
        if components != tesscoord_components {
            return Err(metal(format!(
                "position_in_patch has {components} components but the patch domain needs {tesscoord_components}"
            )));
        }
    }
    let patch_id_offset = 0u32;
    let tesscoord_offset = 8u32;
    let instance_offset = tesscoord_offset + tesscoord_components * 4;
    let mut cursor = instance_offset + 4;
    let mut fields = Vec::new();
    for (index, (descriptor, field_ty)) in entry
        .outputs
        .iter()
        .zip(return_fields.iter().copied())
        .enumerate()
    {
        let name = descriptor
            .name
            .clone()
            .unwrap_or_else(|| format!("field{index}"));
        let layout = descriptor
            .type_name
            .as_deref()
            .and_then(crate::msl::parse_layout_text);
        let plan = plan_field(
            &module,
            name,
            built_in_of(&descriptor.kind),
            field_ty,
            index as u32,
            &mut cursor,
            layout.as_ref(),
        )?;
        fields.push((plan, field_ty));
    }
    let stride = align_up(cursor, 16)?.max(16);
    let control_points_input = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.patch_control_point_input");
    let mut cage_spec: Option<(u32, u32, FieldPlanType, u32, Option<u32>)> = None;
    let mut cage_output = None;
    if let Some(argument) = control_points_input {
        let param_ty = function_params
            .get(argument.param_index as usize)
            .copied()
            .ok_or_else(|| metal("tessellation control point parameter type is missing"))?;
        let (cp_ty, _address_space, array_length) = control_point_type(&module, param_ty)?;
        if let Some(count) = array_length
            && count != spec.control_points
        {
            return Err(metal(format!(
                "tessellation control point input has {count} points but the draw uses {}",
                spec.control_points
            )));
        }
        let (field_types, names): (Vec<u32>, Vec<String>) = match module.types.get(cp_ty as usize) {
            Some(Type::Struct { elements, .. }) => (
                elements.clone(),
                (0..elements.len())
                    .map(|index| format!("field{index}"))
                    .collect(),
            ),
            Some(_) => (vec![cp_ty], vec!["point".to_owned()]),
            None => return Err(metal("tessellation control point type is missing")),
        };
        let mut field_layouts: Vec<Option<LayoutType>> = argument
            .layout
            .as_ref()
            .map(|info| {
                info.fields
                    .iter()
                    .map(|field| crate::msl::parse_layout_text(&field.type_name))
                    .collect()
            })
            .unwrap_or_default();
        if field_layouts.len() != field_types.len() {
            field_layouts.clear();
        }
        let mut cage_cursor = 0u32;
        let mut cage_fields = Vec::new();
        for (index, (name, ty)) in names
            .into_iter()
            .zip(field_types.iter().copied())
            .enumerate()
        {
            let layout = field_layouts.get(index).and_then(|entry| entry.as_ref());
            let plan = plan_field(
                &module,
                name,
                None,
                ty,
                index as u32,
                &mut cage_cursor,
                layout,
            )?;
            cage_fields.push((plan, ty));
        }
        let control_point_stride = align_up(cage_cursor, 16)?.max(16);
        let controls_bytes = spec
            .control_points
            .checked_mul(control_point_stride)
            .ok_or(Error::LayoutOverflow)?;
        let patch_stride = align_up(
            CAGE_HEADER_BYTES
                .checked_add(controls_bytes)
                .ok_or(Error::LayoutOverflow)?,
            16,
        )?;
        let records_end = POSTTES_COUNTER_BYTES
            .checked_add(
                record_capacity
                    .checked_add(1)
                    .and_then(|count| count.checked_mul(stride))
                    .ok_or(Error::LayoutOverflow)?,
            )
            .ok_or(Error::LayoutOverflow)?;
        let base_offset = align_up(records_end, 16)?;
        let (_, cp_size) = llvm_size_align(&module, cp_ty, 0)?;
        let slot: Vec<VertexSlot> = cage_fields
            .iter()
            .map(|(plan, _)| plan.slot.clone())
            .collect();
        cage_output = Some(TessCageOutput {
            patch_stride,
            control_point_stride,
            control_points: spec.control_points,
            base_offset,
            capacity: spec.patch_count,
            slot,
        });
        cage_spec = Some((
            argument.param_index,
            cp_ty,
            FieldPlanType {
                fields: cage_fields,
            },
            cp_size,
            array_length,
        ));
    }
    let types = prepare_types(&mut module);
    let mut extra: Vec<i64> = vec![
        i64::from(record_capacity),
        i64::from(record_capacity + 1),
        i64::from(stride),
        i64::from(patch_id_offset),
        i64::from(tesscoord_offset),
        i64::from(instance_offset),
        i64::from(POSTTES_COUNTER_BYTES),
        i64::from(spec.patch_start),
        i64::from(patch_end),
        i64::from(spec.patch_count),
        i64::from(spec.base_instance),
    ];
    for (field, _) in &fields {
        extra.push(i64::from(field.slot.offset));
        for leaf in &field.leaves {
            extra.push(i64::from(leaf.offset));
        }
    }
    if let Some((_, cp_ty, cage, cp_size, _)) = &cage_spec {
        let output = cage_output.as_ref().expect("cage output exists");
        extra.push(i64::from(output.base_offset));
        extra.push(i64::from(output.patch_stride));
        extra.push(i64::from(output.control_point_stride));
        extra.push(i64::from(output.control_points));
        extra.push(i64::from(CAGE_HEADER_BYTES));
        extra.push(i64::from(*cp_size));
        for (slot_index, (field, _)) in cage.fields.iter().enumerate() {
            extra.push(i64::from(field.slot.offset));
            for leaf in &field.leaves {
                extra.push(i64::from(leaf.offset));
                let path = if matches!(module.types.get(*cp_ty as usize), Some(Type::Struct { .. }))
                {
                    let mut path = vec![slot_index as u64];
                    path.extend_from_slice(&leaf.path);
                    path
                } else {
                    leaf.path.clone()
                };
                extra.push(i64::from(field_value_offset(&module, *cp_ty, &path, 0)?));
            }
        }
    }
    ensure_common_constants(&mut module, &extra)?;
    let (atomic_callee, atomic_ty) = declare_atomic_add(&mut module, &types)?;
    let old_count = old_param_count(&module, global_index)?;
    let buffer_index = choose_buffer_index(&entry, reserved_buffers)?;
    let mut params = vec![types.ptr1_i8];
    let mut metadata = vec![AddedArgument::Buffer {
        location: buffer_index,
        type_name: "uchar",
        arg_name: "__lampas_tess_buffer",
    }];
    let mut added_patch_offset: Option<usize> = None;
    let mut added_position_offset: Option<usize> = None;
    let patch_is_new = patch_param.is_none();
    if patch_is_new {
        let i32_ty = module.ensure_type(Type::Integer(32));
        added_patch_offset = Some(metadata.len());
        params.push(i32_ty);
        metadata.push(AddedArgument::Builtin {
            kind: "air.patch_id",
            type_name: "uint",
            arg_name: "__lampas_tess_patch_builtin",
        });
    }
    let position_is_new = position_param.is_none();
    if position_is_new {
        let float = module.ensure_type(Type::Float);
        let vector = module.ensure_type(Type::Vector {
            count: u64::from(tesscoord_components),
            element: float,
            scalable: false,
        });
        added_position_offset = Some(metadata.len());
        params.push(vector);
        metadata.push(AddedArgument::Builtin {
            kind: "air.position_in_patch",
            type_name: if tesscoord_components == 2 {
                "float2"
            } else {
                "float3"
            },
            arg_name: "__lampas_tess_coord_builtin",
        });
    }
    let added = append_arguments(
        &mut module,
        function,
        global_index,
        old_count,
        &params,
        &metadata,
    )?;
    let buffer_arg = added[0];
    let module_count = module.module_value_count();
    let arg_id = |param_index: u32| -> u32 { module_count + param_index };
    let patch_arg = match patch_param {
        Some(argument) => arg_id(argument.param_index),
        None => added[*added_patch_offset.as_ref().expect("added patch arg")],
    };
    let position_arg = match position_param {
        Some(argument) => arg_id(argument.param_index),
        None => added[*added_position_offset.as_ref().expect("added position arg")],
    };
    let instance_arg = instance_param.map(|argument| arg_id(argument.param_index));
    let patch_arg_ty = match patch_param {
        Some(argument) => function_params
            .get(argument.param_index as usize)
            .copied()
            .unwrap_or(types.i32),
        None => types.i32,
    };
    let position_ty = match position_param {
        Some(argument) => function_params
            .get(argument.param_index as usize)
            .copied()
            .unwrap_or(types.f32),
        None => module
            .type_index(&Type::Vector {
                count: u64::from(tesscoord_components),
                element: types.f32,
                scalable: false,
            })
            .ok_or_else(|| metal("tessellation position type is missing"))?,
    };
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| metal("function body is missing"))?
        .clone();
    let mut writes: Vec<(usize, Code)> = Vec::new();
    for (instruction_index, instruction) in snapshot.instructions.iter().enumerate() {
        let Instruction::Ret {
            operand: Some(value),
        } = instruction
        else {
            continue;
        };
        let return_value = *value;
        let mut code = Code::new();
        let mut writer = BufferWriter {
            module: &mut module,
            types,
            buffer: buffer_arg,
        };
        let i32_ty = writer.types.i32;
        let patch_word = match writer.module.types.get(patch_arg_ty as usize) {
            Some(Type::Integer(32)) => patch_arg,
            Some(Type::Integer(width)) if *width < 32 => code.cast(1, i32_ty, patch_arg),
            Some(Type::Integer(_)) => code.cast(0, i32_ty, patch_arg),
            _ => patch_arg,
        };
        let position_element = match writer.module.types.get(position_ty as usize) {
            Some(Type::Vector { element, .. }) => *element,
            _ => position_ty,
        };
        let mut coords = Vec::new();
        for component in 0..tesscoord_components {
            let coordinate = if position_element == position_ty {
                position_arg
            } else {
                extract_element(
                    writer.module,
                    &mut code,
                    position_arg,
                    component,
                    position_element,
                )?
            };
            let word = if position_element == writer.types.f32 {
                code.cast(11, i32_ty, coordinate)
            } else if position_element == writer.types.f64 {
                let float = code.cast(7, writer.types.f32, coordinate);
                code.cast(11, i32_ty, float)
            } else if position_element == writer.types.f16 {
                let float = code.cast(8, writer.types.f32, coordinate);
                code.cast(11, i32_ty, float)
            } else {
                coordinate
            };
            coords.push(word);
        }
        let instance_word = match instance_arg {
            Some(argument) => {
                let ty = instance_param
                    .and_then(|descriptor| function_params.get(descriptor.param_index as usize))
                    .copied()
                    .unwrap_or(types.i32);
                match writer.module.types.get(ty as usize) {
                    Some(Type::Integer(32)) => argument,
                    Some(Type::Integer(width)) if *width < 32 => code.cast(1, i32_ty, argument),
                    Some(Type::Integer(_)) => code.cast(0, i32_ty, argument),
                    _ => argument,
                }
            }
            None => i32_id(writer.module, i64::from(spec.base_instance))?,
        };
        let old = call_atomic_add(
            writer.module,
            &mut code,
            &writer.types,
            atomic_callee,
            atomic_ty,
            buffer_arg,
        )?;
        let capacity = i32_id(writer.module, i64::from(record_capacity))?;
        let below = code.cmp(36, i32_ty, old, capacity, writer.types.i1, false);
        let slot = code.select(below, old, capacity, i32_ty);
        let base = binop_mul(writer.module, &mut code, i32_ty, slot, i64::from(stride))?;
        let base = binop_add(
            writer.module,
            &mut code,
            i32_ty,
            base,
            i64::from(POSTTES_COUNTER_BYTES),
        )?;
        let patch_offset = binop_add(
            writer.module,
            &mut code,
            i32_ty,
            base,
            i64::from(patch_id_offset),
        )?;
        writer.store_i32(&mut code, patch_offset, patch_word)?;
        for (component, coord) in coords.iter().enumerate() {
            let offset = binop_add(
                writer.module,
                &mut code,
                i32_ty,
                base,
                i64::from(tesscoord_offset + component as u32 * 4),
            )?;
            writer.store_i32(&mut code, offset, *coord)?;
        }
        let instance_offset_value = binop_add(
            writer.module,
            &mut code,
            i32_ty,
            base,
            i64::from(instance_offset),
        )?;
        writer.store_i32(&mut code, instance_offset_value, instance_word)?;
        for (field_index, (field, field_ty)) in fields.iter().enumerate() {
            let field_value = if return_is_struct {
                code.extract_value(return_value, &[field_index as u64], *field_ty)
            } else {
                return_value
            };
            for leaf in &field.leaves {
                let leaf_value = extract_value_path(
                    writer.module,
                    &mut code,
                    field_value,
                    *field_ty,
                    &leaf.path,
                )?;
                let offset = binop_add(
                    writer.module,
                    &mut code,
                    i32_ty,
                    base,
                    i64::from(field.slot.offset + leaf.offset),
                )?;
                if let Some(layout) = &leaf.layout {
                    writer.write_layout_words(
                        &mut code,
                        offset,
                        leaf_value,
                        leaf.ty,
                        layout,
                        leaf.components,
                    )?;
                } else {
                    writer.write_word_components(
                        &mut code,
                        offset,
                        leaf_value,
                        leaf.ty,
                        leaf.scalar,
                        leaf.components,
                    )?;
                }
            }
        }
        if let Some((param_index, cp_ty, cage, cp_size, array_length)) = &cage_spec {
            let output = cage_output.as_ref().expect("cage output exists");
            let i1 = writer.types.i1;
            let in_start = code.cmp(
                35,
                i32_ty,
                patch_word,
                i32_id(writer.module, i64::from(spec.patch_start))?,
                i1,
                false,
            );
            let in_end = code.cmp(
                36,
                i32_ty,
                patch_word,
                i32_id(writer.module, i64::from(patch_end))?,
                i1,
                false,
            );
            let mut valid = code.binop(BinopKind::And, i1, in_start, in_end);
            if instance_arg.is_some() {
                let expected = i32_id(writer.module, i64::from(spec.base_instance))?;
                let same = code.cmp(32, i32_ty, instance_word, expected, i1, false);
                valid = code.binop(BinopKind::And, i1, valid, same);
            }
            let shifted = code.binop(
                BinopKind::Sub,
                i32_ty,
                patch_word,
                i32_id(writer.module, i64::from(spec.patch_start))?,
            );
            let scratch_slot = i32_id(writer.module, i64::from(spec.patch_count))?;
            let cage_slot = code.select(valid, shifted, scratch_slot, i32_ty);
            let cage_base = binop_mul(
                writer.module,
                &mut code,
                i32_ty,
                cage_slot,
                i64::from(output.patch_stride),
            )?;
            let cage_base = binop_add(
                writer.module,
                &mut code,
                i32_ty,
                cage_base,
                i64::from(output.base_offset),
            )?;
            let flag_offset = binop_add(writer.module, &mut code, i32_ty, cage_base, 0)?;
            writer.store_i32(&mut code, flag_offset, i32_id(writer.module, 1)?)?;
            let patch_offset = binop_add(writer.module, &mut code, i32_ty, cage_base, 4)?;
            writer.store_i32(&mut code, patch_offset, patch_word)?;
            let instance_offset_value = binop_add(writer.module, &mut code, i32_ty, cage_base, 8)?;
            writer.store_i32(&mut code, instance_offset_value, instance_word)?;
            let param_ty = function_params
                .get(*param_index as usize)
                .copied()
                .ok_or_else(|| metal("tessellation control point parameter type is missing"))?;
            let pointer_form = matches!(
                writer.module.types.get(param_ty as usize),
                Some(Type::TypedPointer { .. })
            );
            let source_base = if pointer_form {
                Some(arg_id(*param_index))
            } else if let Some(count) = array_length {
                if *count != spec.control_points {
                    return Err(metal("tessellation control point count mismatch"));
                }
                Some(arg_id(*param_index))
            } else {
                None
            };
            let address_space = match writer.module.types.get(param_ty as usize) {
                Some(Type::TypedPointer { address_space, .. }) => *address_space,
                _ => 0,
            };
            for control_point in 0..spec.control_points {
                let root_offset = if pointer_form {
                    binop_mul(
                        writer.module,
                        &mut code,
                        i32_ty,
                        i32_id(writer.module, i64::from(control_point))?,
                        i64::from(*cp_size),
                    )?
                } else {
                    i32_id(writer.module, 0)?
                };
                for (slot_index, (field, _)) in cage.fields.iter().enumerate() {
                    for leaf in &field.leaves {
                        let value = if pointer_form {
                            let pointer_id = source_base.expect("pointer source exists");
                            let source_offset = if matches!(
                                writer.module.types.get(*cp_ty as usize),
                                Some(Type::Struct { .. })
                            ) {
                                let mut path = vec![slot_index as u64];
                                path.extend_from_slice(&leaf.path);
                                field_value_offset(writer.module, *cp_ty, &path, 0)?
                            } else {
                                field_value_offset(writer.module, *cp_ty, &leaf.path, 0)?
                            };
                            let offset = binop_add(
                                writer.module,
                                &mut code,
                                i32_ty,
                                root_offset,
                                i64::from(source_offset),
                            )?;
                            let (_, align) = llvm_size_align(writer.module, leaf.ty, 0)?;
                            let align_code = match align {
                                0..=1 => 1,
                                2 => 2,
                                4 => 3,
                                _ => 4,
                            };
                            let base = super::emit::pointer_type(
                                writer.module,
                                writer.types.i8,
                                address_space,
                            );
                            let ptr =
                                super::emit::pointer_type(writer.module, leaf.ty, address_space);
                            let base_pointer = code.cast(11, base, pointer_id);
                            let byte_ptr = code.gep(writer.types.i8, base, base_pointer, &[offset]);
                            let pointer = code.cast(11, ptr, byte_ptr);
                            code.load_aligned(leaf.ty, pointer, align_code)
                        } else {
                            let root = source_base.ok_or_else(|| {
                                metal("tessellation control point input form is unsupported")
                            })?;
                            let array_value =
                                code.extract_value(root, &[control_point as u64], *cp_ty);
                            if matches!(
                                writer.module.types.get(*cp_ty as usize),
                                Some(Type::Struct { .. })
                            ) {
                                let mut indices = vec![slot_index as u64];
                                indices.extend_from_slice(&leaf.path);
                                code.extract_value(array_value, &indices, leaf.ty)
                            } else {
                                extract_value_path(
                                    writer.module,
                                    &mut code,
                                    array_value,
                                    *cp_ty,
                                    &leaf.path,
                                )?
                            }
                        };
                        let target = binop_add(
                            writer.module,
                            &mut code,
                            i32_ty,
                            cage_base,
                            i64::from(
                                CAGE_HEADER_BYTES
                                    + control_point * output.control_point_stride
                                    + field.slot.offset
                                    + leaf.offset,
                            ),
                        )?;
                        if let Some(layout) = &leaf.layout {
                            writer.write_layout_words(
                                &mut code,
                                target,
                                value,
                                leaf.ty,
                                layout,
                                leaf.components,
                            )?;
                        } else {
                            writer.write_word_components(
                                &mut code,
                                target,
                                value,
                                leaf.ty,
                                leaf.scalar,
                                leaf.components,
                            )?;
                        }
                    }
                }
            }
        }
        writes.push((instruction_index, code));
    }
    if writes.is_empty() {
        return Err(metal("post-tessellation vertex function never returns"));
    }
    writes.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    for (index, code) in writes {
        let mut editor = BodyEditor::new(&mut module, global_index)?;
        editor.insert(index, code)?;
    }
    let encoded = super::encode(&module)?;
    Ok(TessInstrumented {
        bitcode: encoded,
        output: TessOutput {
            stride,
            patch_id_offset,
            tesscoord_offset,
            tesscoord_components,
            instance_offset,
            record_capacity,
            slot: fields.into_iter().map(|(field, _)| field.slot).collect(),
            cage: cage_output,
        },
        buffer_index,
    })
}

struct FieldPlanType {
    fields: Vec<(FieldPlan, u32)>,
}
