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
    format_param: Option<u32>,
}

struct SitePlan {
    instruction: usize,
    site: MessageSite,
    specs: Vec<MessageFormatArgument>,
    wrapper_format: Option<u32>,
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
        let mut found = false;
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
            found = true;
            let format_param = args.get(3).and_then(|format| {
                let local = format.checked_sub(module_count)?;
                (usize::try_from(local).ok()? < param_count).then_some(local)
            });
            wrappers.insert(global_index, WrapperInfo { format_param });
            break;
        }
        let _ = found;
    }
    wrappers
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
            if !specs.is_empty() {
                return Err(metal(
                    "air.os_log calls with format arguments must be intercepted at their variadic wrapper call site",
                ));
            }
            let site = site_base
                .checked_add(plans.len() as u32)
                .ok_or_else(|| metal("shader message site overflow"))?;
            plans.push(SitePlan {
                instruction: instruction_index,
                site: MessageSite {
                    site,
                    stage: stage.shader_stage(),
                    format,
                    arguments: Vec::new(),
                },
                specs,
                wrapper_format: None,
            });
            continue;
        }
        let Some(info) = wrappers.get(&callee_index) else {
            continue;
        };
        let format_param = info.format_param.ok_or_else(|| {
            metal("os_log wrapper does not pass a format parameter to air.os_log")
        })?;
        let format_value = args
            .get(format_param as usize)
            .copied()
            .ok_or_else(|| metal("os_log wrapper call has fewer arguments than its signature"))?;
        let format = local_string(&module, &snapshot, format_value, 0)
            .ok_or_else(|| metal("os_log format argument is not a constant literal"))?;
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
        plans.push(SitePlan {
            instruction: instruction_index,
            site: MessageSite {
                site,
                stage: stage.shader_stage(),
                format,
                arguments,
            },
            specs,
            wrapper_format: Some(format_param),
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
        let Instruction::Call { varargs, .. } = snapshot
            .instructions
            .get(plan.instruction)
            .ok_or_else(|| metal("message call instruction is missing"))?
        else {
            return Err(metal("message call instruction changed"));
        };
        let payload_values: Vec<u32> = if plan.wrapper_format.is_some() {
            varargs.clone()
        } else {
            Vec::new()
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
