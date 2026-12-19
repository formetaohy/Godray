use std::collections::BTreeMap;

use crate::error::{Error, Result};
use crate::message::{
    HEADER_BYTES, MAX_CAPACITY, MessageArgument, MessageFormatArgument, MessageSite, RECORD_BYTES,
    parse_format,
};
use crate::trace::TraceStage;

use super::build::{BodyEditor, Code};
use super::emit::{
    AddedArgument, BufferWriter, append_arguments, call_atomic_add, choose_buffer_index,
    declare_atomic_add, ensure_common_constants, i32_id, invocation_words, metal, old_param_count,
    prepare_types, validate_stage, write_message_payload,
};
use super::interface;
use super::ir::*;

pub struct MessageInstrumented {
    pub bitcode: Vec<u8>,
    pub sites: Vec<MessageSite>,
    pub buffer_index: u32,
    pub capacity: u32,
}

struct WrapperInfo {
    format: WrapperFormat,
}

enum WrapperFormat {
    Parameter(u32),
    Literal(String),
}

enum SitePayload {
    Empty,
    Varargs,
    Materialized,
}

struct SitePlan {
    instruction: usize,
    site: MessageSite,
    specs: Vec<MessageFormatArgument>,
    payload: SitePayload,
}

fn constant_value(module: &Module, id: u32) -> Option<&Constant> {
    if let Some(ValueKind::Constant(constant)) = module.value_kinds.get(id as usize) {
        return Some(constant);
    }
    module.module_constant(id)
}

fn constant_bytes(module: &Module, id: u32, depth: u32) -> Option<String> {
    if depth > 8 {
        return None;
    }
    match constant_value(module, id)? {
        Constant::ZeroString { bytes, .. } => {
            let end = bytes
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(bytes.len());
            Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
        }
        Constant::Aggregate { elements } | Constant::Data { elements, .. } => {
            let mut out = Vec::new();
            for element in elements {
                let value = u32::try_from(*element).ok()?;
                match constant_value(module, value) {
                    Some(Constant::ZeroString { bytes, .. }) => {
                        out.extend_from_slice(bytes);
                    }
                    Some(Constant::Integer { value, width }) if *width <= 8 => {
                        out.push((*value & 0xff) as u8);
                    }
                    Some(Constant::Integer { value, width }) if *width == 32 => {
                        out.push((*value & 0xff) as u8);
                    }
                    _ => {
                        out.push(u8::try_from(*element).ok()?);
                    }
                }
            }
            let end = out.iter().position(|byte| *byte == 0).unwrap_or(out.len());
            Some(String::from_utf8_lossy(&out[..end]).into_owned())
        }
        Constant::Integer { value, .. } => Some(char::from(u8::try_from(*value).ok()?).to_string()),
        Constant::Gep { operands, .. } => {
            let base = u32::try_from(*operands.first()?).ok()?;
            let text = module_string(module, base, depth + 1)?;
            if operands.len() > 1 {
                let index = operands
                    .last()
                    .and_then(|value| u32::try_from(*value).ok())
                    .and_then(|value| module.integer_value(value))
                    .unwrap_or(0);
                let start = usize::try_from(index).ok()?;
                if start > text.len() {
                    return None;
                }
                return Some(text[start..].to_owned());
            }
            Some(text)
        }
        _ => None,
    }
}

fn module_string(module: &Module, id: u32, depth: u32) -> Option<String> {
    if depth > 12 {
        return None;
    }
    match module.value_kinds.get(id as usize)? {
        ValueKind::Global(index) => {
            let global = module.globals.get(*index)?;
            if global.kind != GlobalKind::Variable {
                return None;
            }
            let initializer = u32::try_from(global.initializer?).ok()?;
            constant_bytes(module, initializer, depth + 1)
        }
        ValueKind::Constant(_) => constant_bytes(module, id, depth + 1),
        _ => None,
    }
}

fn local_string(module: &Module, body: &FunctionBody, id: u32, depth: u32) -> Option<String> {
    if depth > 12 {
        return None;
    }
    if id < module.module_value_count() {
        return module_string(module, id, depth);
    }
    let index = body
        .instruction_values
        .iter()
        .position(|value| *value == Some(id))?;
    match body.instructions.get(index)? {
        Instruction::Gep { operands, .. } => {
            let base = *operands.first()?;
            let text = if base < module.module_value_count() {
                module_string(module, base, depth + 1)?
            } else {
                local_string(module, body, base, depth + 1)?
            };
            if operands.len() > 1 {
                let index = operands
                    .last()
                    .copied()
                    .and_then(|value| module.integer_value(value))
                    .unwrap_or(0);
                let start = usize::try_from(index).ok()?;
                if start > text.len() {
                    return None;
                }
                return Some(text[start..].to_owned());
            }
            Some(text)
        }
        Instruction::Cast { operand, .. } | Instruction::Unop { operand, .. } => {
            local_string(module, body, *operand, depth + 1)
        }
        _ => None,
    }
}

fn callee_global(module: &Module, callee: u32) -> Option<(usize, &GlobalValue)> {
    match module.value_kinds.get(callee as usize)? {
        ValueKind::Global(index) => {
            let global = module.globals.get(*index)?;
            (global.kind == GlobalKind::Function).then_some((*index, global))
        }
        _ => None,
    }
}

fn collect_wrappers(module: &Module) -> BTreeMap<usize, WrapperInfo> {
    let mut wrappers = BTreeMap::new();
    let module_count = module.module_value_count();
    for (global_index, global) in module.globals.iter().enumerate() {
        if global.kind != GlobalKind::Function {
            continue;
        }
        let Some(body) = module.function_body(global_index) else {
            continue;
        };
        let Some(Type::Function { params, .. }) = module.types.get(global.type_id as usize) else {
            continue;
        };
        let param_count = params.len();
        for instruction in &body.instructions {
            let Instruction::Call { callee, args, .. } = instruction else {
                continue;
            };
            let Some((_, callee_value)) = callee_global(module, *callee) else {
                continue;
            };
            if callee_value.name != "air.os_log" {
                continue;
            }
            let Some(format_value) = args.get(3).copied() else {
                continue;
            };
            let format = match format_value
                .checked_sub(module_count)
                .and_then(|local| usize::try_from(local).ok())
                .filter(|local| *local < param_count)
            {
                Some(param) => WrapperFormat::Parameter(param as u32),
                None => match local_string(module, body, format_value, 0) {
                    Some(text) => WrapperFormat::Literal(text),
                    None => continue,
                },
            };
            wrappers.insert(global_index, WrapperInfo { format });
            break;
        }
    }
    wrappers
}

fn is_pointer_type(module: &Module, ty: u32) -> bool {
    matches!(
        module.types.get(ty as usize),
        Some(Type::TypedPointer { .. } | Type::Pointer { .. })
    )
}

fn body_integer(module: &Module, body: &FunctionBody, id: u32) -> Option<i64> {
    if let Some(value) = module.integer_value(id) {
        return Some(value);
    }
    if id >= module.module_value_count()
        && let Some(entry) = body
            .local_constants
            .get((id - module.module_value_count()) as usize)
        && let Constant::Integer { value, .. } = &entry.constant
    {
        return Some(*value);
    }
    None
}

fn llvm_size_align(module: &Module, ty: u32, depth: u32) -> Option<(i64, i64)> {
    if depth > 32 {
        return None;
    }
    Some(match module.types.get(ty as usize)? {
        Type::Void => (0, 1),
        Type::Integer(1 | 8) => (1, 1),
        Type::Integer(16) | Type::Half | Type::BFloat => (2, 2),
        Type::Integer(32) | Type::Float => (4, 4),
        Type::Integer(64) | Type::Double => (8, 8),
        Type::TypedPointer { .. } | Type::Pointer { .. } => (8, 8),
        Type::Vector {
            count,
            element,
            scalable: false,
        } => {
            let (element_size, element_align) = llvm_size_align(module, *element, depth + 1)?;
            let size = element_size.checked_mul(i64::try_from(*count).ok()?)?;
            let align = element_align.max(
                i64::try_from(u64::try_from(size.max(1)).ok()?.next_power_of_two().min(16)).ok()?,
            );
            (size, align)
        }
        Type::Array { count, element } => {
            let (size, align) = llvm_size_align(module, *element, depth + 1)?;
            (size.checked_mul(i64::try_from(*count).ok()?)?, align)
        }
        Type::Struct {
            elements, packed, ..
        } => {
            let mut offset = 0i64;
            let mut max_align = 1i64;
            for element in elements {
                let (size, align) = llvm_size_align(module, *element, depth + 1)?;
                max_align = max_align.max(align);
                if !packed {
                    let remainder = offset % align;
                    if remainder != 0 {
                        offset += align - remainder;
                    }
                }
                offset = offset.checked_add(size)?;
            }
            if !packed {
                let remainder = offset % max_align;
                if remainder != 0 {
                    offset += max_align - remainder;
                }
            }
            (offset, max_align)
        }
        _ => return None,
    })
}

fn instruction_position(body: &FunctionBody, id: u32) -> Option<usize> {
    body.instruction_values
        .iter()
        .position(|value| *value == Some(id))
}

fn gep_offset(
    module: &Module,
    body: &FunctionBody,
    pointee_ty: u32,
    operands: &[u32],
) -> Option<i64> {
    let first = *operands.first()?;
    let first_index = body_integer(module, body, first)?;
    let (size, _) = llvm_size_align(module, pointee_ty, 0)?;
    let mut offset = first_index.checked_mul(size)?;
    let mut ty = pointee_ty;
    for operand in &operands[1..] {
        let index = body_integer(module, body, *operand)?;
        match module.types.get(ty as usize)? {
            Type::Struct {
                elements, packed, ..
            } => {
                let field = usize::try_from(index).ok()?;
                let mut cursor = 0i64;
                let mut field_ty = None;
                for (candidate, element) in elements.iter().enumerate() {
                    let (element_size, align) = llvm_size_align(module, *element, 0)?;
                    if !packed {
                        let remainder = cursor % align;
                        if remainder != 0 {
                            cursor += align - remainder;
                        }
                    }
                    if candidate == field {
                        offset = offset.checked_add(cursor)?;
                        field_ty = Some(*element);
                        break;
                    }
                    cursor = cursor.checked_add(element_size)?;
                }
                ty = field_ty?;
            }
            Type::Array { element, .. } | Type::Vector { element, .. } => {
                let (element_size, _) = llvm_size_align(module, *element, 0)?;
                offset = offset.checked_add(index.checked_mul(element_size)?)?;
                ty = *element;
            }
            _ => return None,
        }
    }
    Some(offset)
}

fn trace_pointer(
    module: &Module,
    body: &FunctionBody,
    id: u32,
    before: usize,
    depth: u32,
) -> Option<(u32, i64)> {
    if depth > 16 || id < module.module_value_count() {
        return None;
    }
    let position = instruction_position(body, id)?;
    if position >= before {
        return None;
    }
    match body.instructions.get(position)? {
        Instruction::Alloca { result_ty, .. } => {
            is_pointer_type(module, *result_ty).then_some((id, 0))
        }
        Instruction::Gep {
            pointee_ty,
            result_type,
            operands,
            ..
        } => {
            if !is_pointer_type(module, *result_type) {
                return None;
            }
            let base_id = *operands.first()?;
            let (base, base_offset) = trace_pointer(module, body, base_id, position, depth + 1)?;
            let delta = gep_offset(module, body, *pointee_ty, &operands[1..])?;
            Some((base, base_offset.checked_add(delta)?))
        }
        Instruction::Cast {
            opcode,
            operand,
            result_ty,
            ..
        } => {
            if !matches!(*opcode, 11 | 12) || !is_pointer_type(module, *result_ty) {
                return None;
            }
            trace_pointer(module, body, *operand, position, depth + 1)
        }
        Instruction::Load {
            result_ty, pointer, ..
        } => {
            if !is_pointer_type(module, *result_ty) {
                return None;
            }
            let (slot_base, slot_offset) =
                trace_pointer(module, body, *pointer, position, depth + 1)?;
            let mut stored = None;
            for (store_position, instruction) in body.instructions.iter().enumerate().take(position)
            {
                let Instruction::Store { value, pointer, .. } = instruction else {
                    continue;
                };
                if let Some((store_base, store_offset)) =
                    trace_pointer(module, body, *pointer, store_position, depth + 1)
                    && store_base == slot_base
                    && store_offset == slot_offset
                {
                    stored = Some((*value, store_position));
                }
            }
            let (value, store_position) = stored?;
            trace_pointer(module, body, value, store_position, depth + 1)
        }
        _ => None,
    }
}

fn collect_materialized_values(
    module: &Module,
    body: &FunctionBody,
    call_index: usize,
    base: u32,
    base_offset: i64,
    specs: &[MessageFormatArgument],
    depth: u32,
) -> Option<Vec<u32>> {
    if depth > 8 {
        return None;
    }
    let mut stores: BTreeMap<i64, u32> = BTreeMap::new();
    let mut pointer_stores: Vec<(u32, usize)> = Vec::new();
    for (position, instruction) in body.instructions.iter().enumerate().take(call_index) {
        let Instruction::Store { value, pointer, .. } = instruction else {
            continue;
        };
        let Some((store_base, store_offset)) = trace_pointer(module, body, *pointer, position, 0)
        else {
            continue;
        };
        if store_base != base {
            continue;
        }
        let Some(relative) = store_offset.checked_sub(base_offset) else {
            continue;
        };
        if relative < 0 {
            continue;
        }
        let value_ty = module.value_type(Some(body), *value)?;
        if is_pointer_type(module, value_ty) {
            pointer_stores.push((*value, position));
        } else {
            stores.insert(relative, *value);
        }
    }
    if stores.len() == specs.len() && (!stores.is_empty() || specs.is_empty()) {
        return Some(stores.into_values().collect());
    }
    if !stores.is_empty() {
        return None;
    }
    for (value, position) in pointer_stores.into_iter().rev() {
        if let Some((nested_base, nested_offset)) = trace_pointer(module, body, value, position, 0)
            && let Some(values) = collect_materialized_values(
                module,
                body,
                call_index,
                nested_base,
                nested_offset,
                specs,
                depth + 1,
            )
        {
            return Some(values);
        }
    }
    None
}

fn materialized_arguments(
    module: &Module,
    body: &FunctionBody,
    call_index: usize,
    args: &[u32],
    specs: &[MessageFormatArgument],
) -> Option<Vec<u32>> {
    let pointer = *args.get(4)?;
    let (base, base_offset) = trace_pointer(module, body, pointer, call_index, 0)?;
    collect_materialized_values(module, body, call_index, base, base_offset, specs, 0)
}

struct BuiltinSpec {
    kind: &'static str,
    type_name: &'static str,
    components: u64,
    float: bool,
}

fn stage_builtins(stage: TraceStage) -> Vec<BuiltinSpec> {
    match stage {
        TraceStage::Vertex => vec![
            BuiltinSpec {
                kind: "air.vertex_id",
                type_name: "uint",
                components: 0,
                float: false,
            },
            BuiltinSpec {
                kind: "air.instance_id",
                type_name: "uint",
                components: 0,
                float: false,
            },
        ],
        TraceStage::Fragment => vec![BuiltinSpec {
            kind: "air.position",
            type_name: "float4",
            components: 4,
            float: true,
        }],
        TraceStage::Compute | TraceStage::Object | TraceStage::Mesh => vec![BuiltinSpec {
            kind: "air.thread_position_in_grid",
            type_name: "uint3",
            components: 3,
            float: false,
        }],
        TraceStage::Tile => vec![BuiltinSpec {
            kind: "air.pixel_position_in_tile",
            type_name: "uint2",
            components: 2,
            float: false,
        }],
        _ => Vec::new(),
    }
}

fn builtin_llvm_type(module: &mut Module, spec: &BuiltinSpec) -> u32 {
    let element = if spec.float {
        module.ensure_type(Type::Float)
    } else {
        module.ensure_type(Type::Integer(32))
    };
    if spec.components == 0 {
        element
    } else {
        module.ensure_type(Type::Vector {
            count: spec.components,
            element,
            scalable: false,
        })
    }
}

pub fn instrument_messages(
    bitcode: &[u8],
    function: &str,
    stage: TraceStage,
    site_base: u32,
    capacity: u32,
    reserved_buffers: &[u32],
) -> Result<MessageInstrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::MessageCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    validate_stage(stage, "messages")?;
    let mut module = super::decode(bitcode)?;
    let parsed = interface::parse(&module);
    let entry = parsed
        .entry(function, Some(stage.shader_stage()))
        .or_else(|| parsed.by_name(function))
        .cloned()
        .ok_or_else(|| {
            metal(format!(
                "Metal library has no entry metadata for function {function}"
            ))
        })?;
    let global_index = entry.global_index;
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| {
            metal(format!(
                "Metal function {function} has no AIR function body"
            ))
        })?
        .clone();
    let wrappers = collect_wrappers(&module);
    let mut plans: Vec<SitePlan> = Vec::new();
    for (instruction_index, instruction) in snapshot.instructions.iter().enumerate() {
        let Instruction::Call { callee, args, .. } = instruction else {
            continue;
        };
        let Some((callee_index, callee_value)) = callee_global(&module, *callee) else {
            continue;
        };
        if callee_value.name == "air.os_log" {
            let Some(format_value) = args.get(3).copied() else {
                return Err(metal("air.os_log call has too few arguments"));
            };
            let format = local_string(&module, &snapshot, format_value, 0)
                .ok_or_else(|| metal("air.os_log format string is not a constant literal"))?;
            let specs = parse_format(&format)?;
            let payload = if specs.is_empty() {
                SitePayload::Empty
            } else {
                materialized_arguments(
                    &module,
                    &snapshot,
                    instruction_index,
                    args,
                    &specs,
                )
                .ok_or_else(|| {
                    metal(format!(
                        "air.os_log format declares {} argument(s), but they are not materialized as local stores or passed through a variadic os_log wrapper",
                        specs.len()
                    ))
                })?;
                SitePayload::Materialized
            };
            let site = site_base
                .checked_add(plans.len() as u32)
                .ok_or_else(|| metal("shader message site overflow"))?;
            let arguments: Vec<MessageArgument> = specs.iter().map(|spec| spec.argument).collect();
            let source = snapshot
                .instruction_sources
                .get(instruction_index)
                .cloned()
                .flatten();
            plans.push(SitePlan {
                instruction: instruction_index,
                site: MessageSite {
                    site,
                    stage: stage.shader_stage(),
                    format,
                    arguments,
                    source,
                },
                specs,
                payload,
            });
            continue;
        }
        let Some(info) = wrappers.get(&callee_index) else {
            continue;
        };
        let format = match &info.format {
            WrapperFormat::Parameter(format_param) => {
                let format_value = args.get(*format_param as usize).copied().ok_or_else(|| {
                    metal("os_log wrapper call has fewer arguments than its signature")
                })?;
                local_string(&module, &snapshot, format_value, 0)
                    .ok_or_else(|| metal("os_log format argument is not a constant literal"))?
            }
            WrapperFormat::Literal(format) => format.clone(),
        };
        let specs = parse_format(&format)?;
        let payload = match instruction {
            Instruction::Call { varargs, .. } => varargs,
            _ => unreachable!("call matched"),
        };
        if payload.len() != specs.len() {
            return Err(Error::MessageFormat(format!(
                "os_log format declares {} argument(s) but the call passes {}",
                specs.len(),
                payload.len()
            )));
        }
        let site = site_base
            .checked_add(plans.len() as u32)
            .ok_or_else(|| metal("shader message site overflow"))?;
        let arguments: Vec<MessageArgument> = specs.iter().map(|spec| spec.argument).collect();
        let source = snapshot
            .instruction_sources
            .get(instruction_index)
            .cloned()
            .flatten();
        plans.push(SitePlan {
            instruction: instruction_index,
            site: MessageSite {
                site,
                stage: stage.shader_stage(),
                format,
                arguments,
                source,
            },
            specs,
            payload: SitePayload::Varargs,
        });
    }
    if plans.is_empty() {
        return Ok(MessageInstrumented {
            bitcode: bitcode.to_vec(),
            sites: Vec::new(),
            buffer_index: 0,
            capacity,
        });
    }
    let types = prepare_types(&mut module);
    let mut extra_constants: Vec<i64> = vec![
        i64::from(capacity),
        i64::from(capacity + 1),
        256,
        i64::from(RECORD_BYTES),
        i64::from(HEADER_BYTES),
    ];
    for plan in &plans {
        extra_constants.push(i64::from(plan.site.site));
    }
    ensure_common_constants(&mut module, &extra_constants)?;
    let (atomic_callee, atomic_ty) = declare_atomic_add(&mut module, &types)?;
    let old_count = old_param_count(&module, global_index)?;
    let buffer_index = choose_buffer_index(&entry, reserved_buffers)?;
    let mut params = vec![types.ptr1_i8];
    let mut metadata = vec![AddedArgument::Buffer {
        location: buffer_index,
        type_name: "uchar",
        arg_name: "__lampas_message_buffer",
    }];
    let wanted = stage_builtins(stage);
    let mut builtin_param_indexes: Vec<u32> = Vec::new();
    let mut builtin_is_new: Vec<bool> = Vec::new();
    let mut builtin_types: Vec<u32> = Vec::new();
    for spec in &wanted {
        if let Some(argument) = entry
            .arguments
            .iter()
            .find(|argument| argument.kind == spec.kind)
        {
            builtin_param_indexes.push(argument.param_index);
            builtin_is_new.push(false);
            let param_ty = match module
                .types
                .get(module.globals[global_index].type_id as usize)
            {
                Some(Type::Function { params, .. }) => params
                    .get(argument.param_index as usize)
                    .copied()
                    .ok_or_else(|| metal("message builtin parameter type is missing"))?,
                _ => return Err(metal("function type is missing")),
            };
            builtin_types.push(param_ty);
            continue;
        }
        let ty = builtin_llvm_type(&mut module, spec);
        params.push(ty);
        builtin_types.push(ty);
        builtin_param_indexes.push(old_count + metadata.len() as u32);
        builtin_is_new.push(true);
        metadata.push(AddedArgument::Builtin {
            kind: spec.kind,
            type_name: spec.type_name,
            arg_name: "__lampas_message_builtin",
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
    let mut added_builtin = 1usize;
    let mut builtin_values: Vec<Option<u32>> = Vec::new();
    let module_count = module.module_value_count();
    for (position, param_index) in builtin_param_indexes.iter().enumerate() {
        if builtin_is_new[position] {
            builtin_values.push(Some(added[added_builtin]));
            added_builtin += 1;
        } else {
            builtin_values.push(Some(module_count + *param_index));
        }
    }
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| metal("function body is missing"))?
        .clone();
    let mut writes: Vec<(usize, Code)> = Vec::with_capacity(plans.len());
    for plan in &plans {
        let Instruction::Call { args, varargs, .. } =
            snapshot
                .instructions
                .get(plan.instruction)
                .ok_or_else(|| metal("message call instruction is missing"))?
        else {
            return Err(metal("message call instruction changed"));
        };
        let payload_values: Vec<u32> = match &plan.payload {
            SitePayload::Empty => Vec::new(),
            SitePayload::Varargs => varargs.clone(),
            SitePayload::Materialized => {
                materialized_arguments(&module, &snapshot, plan.instruction, args, &plan.specs)
                    .ok_or_else(|| metal("materialized os_log arguments changed"))?
            }
        };
        if payload_values.len() != plan.specs.len() {
            return Err(metal("message call payload changed"));
        }
        let mut payload = Vec::with_capacity(payload_values.len());
        for value in payload_values {
            let ty = module
                .value_type(Some(&snapshot), value)
                .ok_or_else(|| metal("message argument type is missing"))?;
            payload.push((value, ty));
        }
        let mut code = Code::new();
        let mut writer = BufferWriter {
            module: &mut module,
            types,
            buffer: buffer_arg,
        };
        let count = call_atomic_add(
            writer.module,
            &mut code,
            &writer.types,
            atomic_callee,
            atomic_ty,
            buffer_arg,
        )?;
        let capacity_id = i32_id(writer.module, i64::from(capacity))?;
        let i1 = writer.types.i1;
        let i32_ty = writer.types.i32;
        let below = code.cmp(36, i32_ty, count, capacity_id, i1, false);
        let slot = code.select(below, count, capacity_id, i32_ty);
        let base = code.binop(
            BinopKind::Mul,
            i32_ty,
            slot,
            i32_id(writer.module, i64::from(RECORD_BYTES))?,
        );
        let base = code.binop(
            BinopKind::Add,
            i32_ty,
            base,
            i32_id(writer.module, i64::from(HEADER_BYTES))?,
        );
        let site_word = i32_id(writer.module, i64::from(plan.site.site))?;
        writer.store_i32(&mut code, base, site_word)?;
        let invocation = invocation_words(
            writer.module,
            &mut code,
            &writer.types,
            stage,
            &builtin_values,
            &builtin_types,
        )?;
        for (index, word) in invocation.into_iter().enumerate() {
            let offset = super::emit::binop_add(
                writer.module,
                &mut code,
                writer.types.i32,
                base,
                i64::from((index as u32 + 1) * 4),
            )?;
            writer.store_i32(&mut code, offset, word)?;
        }
        write_message_payload(&mut writer, &mut code, base, 5, &payload, &plan.specs)?;
        writes.push((plan.instruction + 1, code));
    }
    writes.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    for (index, code) in writes {
        let mut editor = BodyEditor::new(&mut module, global_index)?;
        editor.insert(index, code)?;
    }
    let encoded = super::encode(&module)?;
    Ok(MessageInstrumented {
        bitcode: encoded,
        sites: plans.into_iter().map(|plan| plan.site).collect(),
        buffer_index,
        capacity,
    })
}
