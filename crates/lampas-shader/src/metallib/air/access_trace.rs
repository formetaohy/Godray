use std::collections::{BTreeSet, HashMap};

use crate::access::{BindingAccess, BindingClass};
use crate::access_trace::{
    HEADER_BYTES, KIND_BINDING, MAX_CAPACITY, RECORD_BYTES, access_flags, class_code, stage_code,
};
use crate::error::{Error, Result};
use crate::trace::TraceStage;

use super::build::{BodyEditor, Code};
use super::emit::{
    self, AddedArgument, BufferWriter, binop_add, call_atomic_add, callee_name,
    ensure_common_constants,
};
use super::interface::{self};
use super::ir::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub bitcode: Vec<u8>,
    pub buffer_index: u32,
    pub sites: usize,
    pub unresolved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ElementExpr {
    Literal(u32),
    Value(u32),
    ValueDiv8(u32),
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Buffer { binding: u32, element: ElementExpr },
    Texture { binding: u32, element: ElementExpr },
    TextureSlot { binding: u32, element: ElementExpr },
    TextureArray { binding: u32 },
}

#[derive(Clone, Debug)]
struct BindingArg {
    param_index: u32,
    binding: u32,
    class: BindingClass,
    array: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SiteSpec {
    instruction: usize,
    access: BindingAccess,
    class: BindingClass,
    binding: u32,
    element: ElementExpr,
}

struct Analysis {
    sites: Vec<SiteSpec>,
    unresolved: bool,
}

fn metal(message: impl Into<String>) -> Error {
    emit::metal(message)
}

fn i32_value(value: u32) -> i64 {
    i64::from(value as i32)
}

fn binding_args(entry: &interface::EntryPoint) -> Vec<BindingArg> {
    let mut bindings = Vec::new();
    for argument in &entry.arguments {
        let Some(location) = argument.location_index else {
            continue;
        };
        match argument.kind.as_str() {
            "air.buffer" | "air.constant" | "air.indirect_buffer" | "air.indirect_constant" => {
                if argument.address_space == Some(3) {
                    continue;
                }
                bindings.push(BindingArg {
                    param_index: argument.param_index,
                    binding: location,
                    class: BindingClass::Buffer,
                    array: argument.location_count.unwrap_or(1) > 1,
                });
            }
            "air.texture" | "air.texture_buffer" => {
                bindings.push(BindingArg {
                    param_index: argument.param_index,
                    binding: location,
                    class: BindingClass::Texture,
                    array: argument.location_count.unwrap_or(1) > 1,
                });
            }
            _ => {}
        }
    }
    bindings
}

fn pointer_address_space(module: &Module, body: &FunctionBody, id: u32) -> Option<u32> {
    let ty = module.value_type(Some(body), id)?;
    match module.types.get(ty as usize)? {
        Type::Pointer { address_space } => Some(*address_space),
        Type::TypedPointer { address_space, .. } => Some(*address_space),
        _ => None,
    }
}

fn is_pointer_type(module: &Module, ty: u32) -> bool {
    matches!(
        module.types.get(ty as usize),
        Some(Type::Pointer { .. } | Type::TypedPointer { .. })
    )
}

fn add_origins(
    origins: &mut HashMap<u32, BTreeSet<Origin>>,
    id: u32,
    incoming: impl IntoIterator<Item = Origin>,
) -> bool {
    let entry = origins.entry(id).or_default();
    let before = entry.len();
    entry.extend(incoming);
    entry.len() != before
}

fn origins_of(origins: &HashMap<u32, BTreeSet<Origin>>, id: u32) -> Vec<Origin> {
    origins
        .get(&id)
        .map(|entries| entries.iter().cloned().collect())
        .unwrap_or_default()
}

fn element_from_value(
    module: &Module,
    body: &FunctionBody,
    id: u32,
    module_count: u32,
) -> ElementExpr {
    if id < module_count {
        return match module.integer_value(id) {
            Some(value) if (0..=i64::from(u32::MAX)).contains(&value) => {
                ElementExpr::Literal(value as u32)
            }
            _ => ElementExpr::Unsupported,
        };
    }
    match module
        .value_type(Some(body), id)
        .and_then(|ty| module.types.get(ty as usize))
    {
        Some(Type::Integer(32)) => ElementExpr::Value(id),
        Some(Type::Integer(64)) => ElementExpr::Value(id),
        Some(Type::Integer(8 | 16)) => ElementExpr::Value(id),
        _ => ElementExpr::Unsupported,
    }
}

fn array_element_expr(
    module: &Module,
    body: &FunctionBody,
    operands: &[u32],
    pointee_ty: u32,
    module_count: u32,
) -> ElementExpr {
    let index = match module.types.get(pointee_ty as usize) {
        Some(Type::Array { .. }) => {
            if operands.len() >= 3 {
                operands[2]
            } else {
                return ElementExpr::Unsupported;
            }
        }
        Some(Type::Pointer { .. } | Type::TypedPointer { .. }) => {
            if operands.len() >= 2 {
                operands[1]
            } else {
                return ElementExpr::Unsupported;
            }
        }
        Some(Type::Integer(8)) => {
            let Some(operand) = operands.get(1).copied() else {
                return ElementExpr::Unsupported;
            };
            return if operand < module_count {
                match module.integer_value(operand) {
                    Some(value) if value >= 0 && value % 8 == 0 && value <= i64::from(u32::MAX) => {
                        ElementExpr::Literal((value / 8) as u32)
                    }
                    _ => ElementExpr::Unsupported,
                }
            } else {
                ElementExpr::ValueDiv8(operand)
            };
        }
        _ => return ElementExpr::Unsupported,
    };
    element_from_value(module, body, index, module_count)
}

fn collect_origins(
    module: &Module,
    body: &FunctionBody,
    bindings: &[BindingArg],
    module_count: u32,
) -> HashMap<u32, BTreeSet<Origin>> {
    let mut origins: HashMap<u32, BTreeSet<Origin>> = HashMap::new();
    for binding in bindings {
        let id = module_count + binding.param_index;
        let origin = match binding.class {
            BindingClass::Buffer => Origin::Buffer {
                binding: binding.binding,
                element: if binding.array {
                    ElementExpr::Unsupported
                } else {
                    ElementExpr::Literal(0)
                },
            },
            BindingClass::Texture if binding.array => Origin::TextureArray {
                binding: binding.binding,
            },
            BindingClass::Texture => Origin::Texture {
                binding: binding.binding,
                element: ElementExpr::Literal(0),
            },
            _ => continue,
        };
        origins.insert(id, BTreeSet::from([origin]));
    }
    for _ in 0..32 {
        let mut changed = false;
        for (index, instruction) in body.instructions.iter().enumerate() {
            let result = body.instruction_values.get(index).copied().flatten();
            match instruction {
                Instruction::Gep {
                    pointee_ty,
                    operands,
                    ..
                } => {
                    let Some(result) = result else {
                        continue;
                    };
                    let Some(base) = operands.first().copied() else {
                        continue;
                    };
                    let mut incoming = Vec::new();
                    for origin in origins_of(&origins, base) {
                        match origin {
                            Origin::Buffer { binding, element } => {
                                incoming.push(Origin::Buffer { binding, element });
                            }
                            Origin::Texture { binding, element } => {
                                incoming.push(Origin::Texture { binding, element });
                            }
                            Origin::TextureSlot { binding, element } => {
                                incoming.push(Origin::TextureSlot { binding, element });
                            }
                            Origin::TextureArray { binding } => {
                                let element = array_element_expr(
                                    module,
                                    body,
                                    operands,
                                    *pointee_ty,
                                    module_count,
                                );
                                incoming.push(Origin::TextureSlot { binding, element });
                            }
                        }
                    }
                    changed |= add_origins(&mut origins, result, incoming);
                }
                Instruction::Cast {
                    operand, result_ty, ..
                } => {
                    if let Some(result) = result
                        && is_pointer_type(module, *result_ty)
                    {
                        let incoming = origins_of(&origins, *operand);
                        changed |= add_origins(&mut origins, result, incoming);
                    }
                }
                Instruction::Phi { incoming, .. } => {
                    if let Some(result) = result {
                        let values: Vec<Origin> = incoming
                            .iter()
                            .flat_map(|(value, _)| origins_of(&origins, *value))
                            .collect();
                        changed |= add_origins(&mut origins, result, values);
                    }
                }
                Instruction::Select {
                    true_value,
                    false_value,
                    ..
                } => {
                    if let Some(result) = result {
                        let mut values = origins_of(&origins, *true_value);
                        values.extend(origins_of(&origins, *false_value));
                        changed |= add_origins(&mut origins, result, values);
                    }
                }
                Instruction::Load {
                    pointer, result_ty, ..
                } => {
                    let Some(result) = result else {
                        continue;
                    };
                    if !is_pointer_type(module, *result_ty) {
                        continue;
                    }
                    let mut incoming = Vec::new();
                    for origin in origins_of(&origins, *pointer) {
                        match origin {
                            Origin::Buffer { binding, element } => {
                                incoming.push(Origin::Buffer { binding, element });
                            }
                            Origin::Texture { binding, element } => {
                                incoming.push(Origin::Texture { binding, element });
                            }
                            Origin::TextureSlot { binding, element } => {
                                incoming.push(Origin::Texture { binding, element });
                            }
                            Origin::TextureArray { binding } => {
                                incoming.push(Origin::TextureSlot {
                                    binding,
                                    element: ElementExpr::Literal(0),
                                });
                            }
                        }
                    }
                    changed |= add_origins(&mut origins, result, incoming);
                }
                _ => {}
            }
        }
        if !changed {
            break;
        }
    }
    origins
}

fn texture_call_access(name: &str) -> Option<BindingAccess> {
    if name.starts_with("air.write_texture") || name.starts_with("air.write_depth") {
        return Some(BindingAccess::from_bools(false, true));
    }
    if name.starts_with("air.sample_")
        || name.starts_with("air.read_")
        || name.starts_with("air.gather_")
        || name.starts_with("air.get_")
        || name.starts_with("air.calculate_")
        || name.starts_with("air.texture_")
        || name.starts_with("air.discard_texture")
        || name.starts_with("air.fence_texture")
    {
        if name.contains("texture_atomic") {
            return Some(BindingAccess::from_bools(true, true));
        }
        return Some(BindingAccess::from_bools(true, false));
    }
    None
}

fn atomic_call_access(name: &str) -> Option<BindingAccess> {
    if !name.starts_with("air.atomic.") && !name.starts_with("air.atomic_") {
        return None;
    }
    if name.contains("load") {
        return Some(BindingAccess::from_bools(true, false));
    }
    if name.contains("store") {
        return Some(BindingAccess::from_bools(false, true));
    }
    Some(BindingAccess::from_bools(true, true))
}

fn origin_has_binding(origins: &[Origin]) -> bool {
    !origins.is_empty()
}

fn analyze(module: &Module, body: &FunctionBody, bindings: &[BindingArg]) -> Analysis {
    let module_count = module.module_value_count();
    let origins = collect_origins(module, body, bindings, module_count);
    let mut sites = Vec::new();
    let mut unresolved = false;
    for (index, instruction) in body.instructions.iter().enumerate() {
        match instruction {
            Instruction::Load { pointer, .. } => {
                let entries = origins_of(&origins, *pointer);
                let mut has_buffer = false;
                for origin in &entries {
                    match origin {
                        Origin::Buffer { binding, element } => {
                            has_buffer = true;
                            if matches!(element, ElementExpr::Unsupported) {
                                unresolved = true;
                                continue;
                            }
                            sites.push(SiteSpec {
                                instruction: index,
                                access: BindingAccess::from_bools(true, false),
                                class: BindingClass::Buffer,
                                binding: *binding,
                                element: element.clone(),
                            });
                        }
                        Origin::TextureSlot { .. } | Origin::Texture { .. } => {}
                        Origin::TextureArray { .. } => unresolved = true,
                    }
                }
                if !has_buffer
                    && entries.is_empty()
                    && pointer_address_space(module, body, *pointer) == Some(1)
                {
                    unresolved = true;
                }
            }
            Instruction::Store { pointer, .. }
            | Instruction::CmpXchg { pointer, .. }
            | Instruction::AtomicRmw { pointer, .. } => {
                let entries = origins_of(&origins, *pointer);
                let mut has_buffer = false;
                for origin in &entries {
                    match origin {
                        Origin::Buffer { binding, element } => {
                            has_buffer = true;
                            if matches!(element, ElementExpr::Unsupported) {
                                unresolved = true;
                                continue;
                            }
                            sites.push(SiteSpec {
                                instruction: index,
                                access: BindingAccess::from_bools(false, true),
                                class: BindingClass::Buffer,
                                binding: *binding,
                                element: element.clone(),
                            });
                        }
                        Origin::TextureSlot { .. } | Origin::Texture { .. } => {}
                        Origin::TextureArray { .. } => unresolved = true,
                    }
                }
                if !has_buffer
                    && entries.is_empty()
                    && pointer_address_space(module, body, *pointer) == Some(1)
                {
                    unresolved = true;
                }
            }
            Instruction::Call {
                callee,
                args,
                varargs,
                ..
            } => {
                let name = callee_name(module, *callee).unwrap_or_default();
                if let Some(access) = texture_call_access(name) {
                    let handle_origins = args
                        .first()
                        .map(|arg| origins_of(&origins, *arg))
                        .unwrap_or_default();
                    let mut found = false;
                    for origin in &handle_origins {
                        if let Origin::Texture { binding, element } = origin {
                            found = true;
                            if matches!(element, ElementExpr::Unsupported) {
                                unresolved = true;
                                continue;
                            }
                            sites.push(SiteSpec {
                                instruction: index,
                                access,
                                class: BindingClass::Texture,
                                binding: *binding,
                                element: element.clone(),
                            });
                        }
                    }
                    for arg in args.iter().skip(1).chain(varargs.iter()) {
                        if origin_has_binding(&origins_of(&origins, *arg)) {
                            unresolved = true;
                        }
                    }
                    if !found {
                        unresolved = true;
                    }
                    continue;
                }
                if let Some(access) = atomic_call_access(name) {
                    let mut found = false;
                    for arg in args.iter().chain(varargs.iter()) {
                        for origin in origins_of(&origins, *arg) {
                            if let Origin::Buffer { binding, element } = origin {
                                found = true;
                                if matches!(element, ElementExpr::Unsupported) {
                                    unresolved = true;
                                    continue;
                                }
                                sites.push(SiteSpec {
                                    instruction: index,
                                    access,
                                    class: BindingClass::Buffer,
                                    binding,
                                    element,
                                });
                            }
                        }
                    }
                    if !found {
                        unresolved = true;
                    }
                    continue;
                }
                for arg in args.iter().chain(varargs.iter()) {
                    if origin_has_binding(&origins_of(&origins, *arg)) {
                        unresolved = true;
                    }
                }
            }
            Instruction::Invoke { args, .. } | Instruction::CallBr { args, .. } => {
                for arg in args {
                    if origin_has_binding(&origins_of(&origins, *arg)) {
                        unresolved = true;
                    }
                }
            }
            _ => {}
        }
    }
    sites.sort_by(|left, right| {
        (
            left.instruction,
            left.class,
            left.binding,
            left.access,
            &left.element,
        )
            .cmp(&(
                right.instruction,
                right.class,
                right.binding,
                right.access,
                &right.element,
            ))
    });
    sites.dedup();
    Analysis { sites, unresolved }
}

fn element_word(
    module: &mut Module,
    code: &mut Code,
    types: &emit::Types,
    body: &FunctionBody,
    element: &ElementExpr,
) -> Result<u32> {
    let module_count = module.module_value_count();
    match element {
        ElementExpr::Literal(value) => emit::i32_id(module, i32_value(*value)),
        ElementExpr::Unsupported => Err(metal("access trace element is unresolved")),
        ElementExpr::Value(id) => {
            if *id < module_count {
                let value = module
                    .integer_value(*id)
                    .ok_or_else(|| metal("access trace element constant is missing"))?;
                return emit::i32_id(module, value);
            }
            let ty = module
                .value_type(Some(body), *id)
                .ok_or_else(|| metal("access trace element type is missing"))?;
            match module.types.get(ty as usize) {
                Some(Type::Integer(32)) => Ok(*id),
                Some(Type::Integer(64)) => Ok(code.cast(0, types.i32, *id)),
                Some(Type::Integer(8 | 16)) => Ok(code.cast(1, types.i32, *id)),
                _ => Err(metal("access trace element has unsupported type")),
            }
        }
        ElementExpr::ValueDiv8(id) => {
            let word = if *id < module_count {
                let value = module
                    .integer_value(*id)
                    .ok_or_else(|| metal("access trace byte offset constant is missing"))?;
                if value % 8 != 0 {
                    return Err(metal("access trace byte offset is not handle aligned"));
                }
                return emit::i32_id(module, value / 8);
            } else {
                let ty = module
                    .value_type(Some(body), *id)
                    .ok_or_else(|| metal("access trace byte offset type is missing"))?;
                match module.types.get(ty as usize) {
                    Some(Type::Integer(32)) => *id,
                    Some(Type::Integer(64)) => code.cast(0, types.i32, *id),
                    _ => return Err(metal("access trace byte offset has unsupported type")),
                }
            };
            let shift = emit::i32_id(module, 3)?;
            Ok(code.binop(BinopKind::Lshr, types.i32, word, shift))
        }
    }
}

fn emit_site(
    writer: &mut BufferWriter<'_>,
    code: &mut Code,
    snapshot: &FunctionBody,
    callee: u32,
    atomic_ty: u32,
    buffer_arg: u32,
    capacity: u32,
    stage: u32,
    site: &SiteSpec,
) -> Result<()> {
    let count = call_atomic_add(
        writer.module,
        code,
        &writer.types,
        callee,
        atomic_ty,
        buffer_arg,
    )?;
    let i32_ty = writer.types.i32;
    let i1_ty = writer.types.i1;
    let capacity_id = emit::i32_id(writer.module, i64::from(capacity))?;
    let below = code.cmp(36, i32_ty, count, capacity_id, i1_ty, false);
    let slot = code.select(below, count, capacity_id, i32_ty);
    let record = emit::i32_id(writer.module, i64::from(RECORD_BYTES))?;
    let base = code.binop(BinopKind::Mul, i32_ty, slot, record);
    let header = emit::i32_id(writer.module, i64::from(HEADER_BYTES))?;
    let base = code.binop(BinopKind::Add, i32_ty, base, header);
    let zero = emit::i32_id(writer.module, 0)?;
    let element = element_word(writer.module, code, &writer.types, snapshot, &site.element)?;
    let words = [
        emit::i32_id(writer.module, i64::from(KIND_BINDING))?,
        emit::i32_id(writer.module, i64::from(access_flags(site.access)))?,
        emit::i32_id(writer.module, i64::from(stage))?,
        emit::i32_id(writer.module, i64::from(class_code(site.class)))?,
        zero,
        emit::i32_id(writer.module, i64::from(site.binding))?,
        element,
        zero,
    ];
    for (index, word) in words.into_iter().enumerate() {
        let offset = binop_add(
            writer.module,
            code,
            i32_ty,
            base,
            i64::from((index as u32) * 4),
        )?;
        writer.store_i32(code, offset, word)?;
    }
    Ok(())
}

pub fn instrument_access_trace(
    bitcode: &[u8],
    function: &str,
    stage: TraceStage,
    capacity: u32,
    reserved_buffers: &[u32],
) -> Result<Instrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::AccessTraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    emit::validate_stage(stage, "access trace")?;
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
    let bindings = binding_args(&entry);
    if bindings.is_empty() {
        return Ok(Instrumented {
            bitcode: bitcode.to_vec(),
            buffer_index: 0,
            sites: 0,
            unresolved: false,
        });
    }
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| {
            metal(format!(
                "Metal function {function} has no AIR function body"
            ))
        })?
        .clone();
    let first = analyze(&module, &snapshot, &bindings);
    if first.unresolved && first.sites.is_empty() {
        return Ok(Instrumented {
            bitcode: bitcode.to_vec(),
            buffer_index: 0,
            sites: 0,
            unresolved: true,
        });
    }
    if first.sites.is_empty() {
        return Ok(Instrumented {
            bitcode: bitcode.to_vec(),
            buffer_index: 0,
            sites: 0,
            unresolved: false,
        });
    }
    if first.unresolved {
        return Ok(Instrumented {
            bitcode: bitcode.to_vec(),
            buffer_index: 0,
            sites: 0,
            unresolved: true,
        });
    }
    let types = emit::prepare_types(&mut module);
    let (callee, atomic_ty) = emit::declare_atomic_add(&mut module, &types)?;
    let mut extra = vec![
        i64::from(capacity),
        i64::from(HEADER_BYTES),
        i64::from(RECORD_BYTES),
    ];
    for site in &first.sites {
        extra.push(i64::from(site.binding));
        if let ElementExpr::Literal(value) = site.element {
            extra.push(i32_value(value));
        }
    }
    ensure_common_constants(&mut module, &extra)?;
    let old_count = emit::old_param_count(&module, global_index)?;
    let buffer_index = emit::choose_buffer_index(&entry, reserved_buffers)?;
    let added = emit::append_arguments(
        &mut module,
        function,
        global_index,
        old_count,
        &[types.ptr1_i8],
        &[AddedArgument::Buffer {
            location: buffer_index,
            type_name: "uchar",
            arg_name: "__lampas_access_buffer",
        }],
    )?;
    let buffer_arg = added[0];
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| metal("function body is missing"))?
        .clone();
    let analysis = analyze(&module, &snapshot, &bindings);
    if analysis.unresolved || analysis.sites.len() != first.sites.len() {
        return Err(metal(
            "Metal access trace analysis changed after instrumentation",
        ));
    }
    let stage_code = stage_code(stage.shader_stage());
    let mut sites = analysis.sites;
    sites.sort_by_key(|site| std::cmp::Reverse(site.instruction));
    let mut insertions: Vec<(usize, Code)> = Vec::new();
    let mut current = None;
    let mut code = Code::new();
    for site in &sites {
        if current != Some(site.instruction) {
            if let Some(instruction) = current {
                insertions.push((instruction, std::mem::take(&mut code)));
            }
            current = Some(site.instruction);
        }
        let mut writer = BufferWriter {
            module: &mut module,
            types,
            buffer: buffer_arg,
        };
        emit_site(
            &mut writer,
            &mut code,
            &snapshot,
            callee,
            atomic_ty,
            buffer_arg,
            capacity,
            stage_code,
            site,
        )?;
    }
    if let Some(instruction) = current {
        insertions.push((instruction, code));
    }
    let count = sites.len();
    insertions.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    for (index, code) in insertions {
        let mut editor = BodyEditor::new(&mut module, global_index)?;
        editor.insert(index, code)?;
    }
    let encoded = super::encode(&module)?;
    Ok(Instrumented {
        bitcode: encoded,
        buffer_index,
        sites: count,
        unresolved: false,
    })
}
