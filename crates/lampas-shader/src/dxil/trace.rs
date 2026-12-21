use std::collections::BTreeMap;

#[cfg(test)]
use crate::dxil::text::entry_export_name;
use crate::dxil::text::{
    EntryPoint, IrType, ModuleText, function_definition_symbol, parse_type, split_top_level,
};
use crate::error::{Error, Result};
use crate::trace::{
    BARRIER_TAG, BarrierKind, BarrierSignature, Invocation, MAX_CAPACITY, ScalarKind, SubgroupOp,
    SubgroupOperation, TraceAccess, TraceMemory, TracePoint, TraceRole, TraceScope, TraceStage,
};

pub const RECORD_BYTES: u32 = 64;
const PAYLOAD_WORD: u32 = 2;
const MAX_PAYLOAD_WORDS: u32 = RECORD_BYTES / 4 - PAYLOAD_WORD;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub ir: String,
    pub points: Vec<TracePoint>,
    pub uav_slot: u32,
    pub capacity: u32,
    pub buffer_bytes: u64,
    pub counter_offset: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryExport {
    pub name: String,
    pub stage: TraceStage,
}

fn module_start(lines: &[&str]) -> Result<usize> {
    lines
        .iter()
        .position(|line| line.starts_with("target datalayout"))
        .or_else(|| {
            lines
                .iter()
                .position(|line| line.starts_with("target triple"))
        })
        .ok_or(Error::DxilMalformed("missing LLVM IR target section"))
}

pub fn library_exports(ir: &str) -> Result<Vec<LibraryExport>> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let mut exports = Vec::new();
    for node in module.entry_node_ids()? {
        let Some(entry) = module.entry_point_from_node(node)? else {
            continue;
        };
        let Some(stage) = module.entry_stage(&entry)? else {
            continue;
        };
        exports.push(LibraryExport {
            name: entry.export_name,
            stage,
        });
    }
    Ok(exports)
}

pub fn instrument(
    ir: &str,
    invocation: Invocation,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    instrument_scope(
        ir,
        TraceScope::Invocation(invocation),
        capacity,
        reserved_uav_slots,
    )
}

pub fn instrument_scope(
    ir: &str,
    scope: TraceScope,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let entry = module
        .entry_point_from_node(entry)?
        .ok_or(Error::DxilMalformed("missing entry point function"))?;
    instrument_module(module, entry, scope, capacity, reserved_uav_slots)
}

pub fn instrument_library(
    ir: &str,
    export: &str,
    invocation: Invocation,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    instrument_library_scope(
        ir,
        export,
        TraceScope::Invocation(invocation),
        capacity,
        reserved_uav_slots,
    )
}

pub fn instrument_library_scope(
    ir: &str,
    export: &str,
    scope: TraceScope,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module.library_entry(export, scope.stage())?;
    instrument_module(module, entry, scope, capacity, reserved_uav_slots)
}

fn instrument_module(
    mut module: ModuleText,
    entry: EntryPoint,
    scope: TraceScope,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::TraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let (major, minor) = module.shader_model();
    let library = module.is_library();
    if let Some(actual) = module.entry_stage(&entry)?
        && actual != scope.stage()
    {
        return Err(Error::DxilUnsupported(format!(
            "shader is a {} shader, not {}",
            actual.name(),
            scope.stage().name()
        )));
    }
    let entry_node = entry.node;
    let entry_symbol = entry.symbol;
    let resource_node = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let trace_resource = module.add_trace_uav(resource_node, reserved_uav_slots, library)?;
    module.ensure_shader_flags(entry_node, scope)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle_lines = module.handle_access(&trace_resource, binding, library)?;
    let guard = module.build_guard(entry_node, scope)?;
    let debug = module.debug_resolver();
    let type_defs = parse_type_defs(&module.body);
    let mut emitter = Emitter {
        points: Vec::new(),
        ssa: BTreeMap::new(),
        capacity,
        counter_address: (capacity + 1) * RECORD_BYTES,
        type_defs: &type_defs,
        debug,
        workgroup: scope.workgroup().is_some(),
        barrier_sites: 0,
    };
    module.transform_function(&entry_symbol, &handle_lines, &guard, &mut emitter)?;
    let points = emitter.points;
    if !points.is_empty() || emitter.barrier_sites > 0 {
        module.ensure_declaration(
            "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
            "nounwind",
        );
        module.ensure_declaration(
            "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
            "nounwind",
        );
    }
    let ir = module.finish();
    Ok(Instrumented {
        ir,
        points,
        uav_slot: trace_resource.slot,
        capacity,
        buffer_bytes: u64::from(capacity + 2) * u64::from(RECORD_BYTES),
        counter_offset: u64::from(capacity + 1) * u64::from(RECORD_BYTES),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Signedness {
    Default,
    Signed,
    Unsigned,
}

#[derive(Clone)]
enum TypeDef {
    Struct(Vec<IrType>),
    Array(IrType, u64),
    Unknown,
}

fn dx_call_arguments(code: &str, callee: &str) -> Option<Vec<String>> {
    let open = code.find(callee)?;
    let rest = &code[open + callee.len()..];
    let paren = rest.find('(')?;
    let body = &rest[paren + 1..];
    let close = body.find(')')?;
    Some(split_top_level(&body[..close]))
}

fn dx_int_argument(arguments: &[String], index: usize) -> Option<u32> {
    let (_, value) = parse_type(arguments.get(index)?.trim())?;
    value.trim().parse::<u32>().ok()
}

fn dx_ssa_argument(arguments: &[String], index: usize, ssa: &BTreeMap<String, u32>) -> Option<u32> {
    let (_, value) = parse_type(arguments.get(index)?.trim())?;
    ssa.get(value.trim()).copied()
}

fn wave_operation(code: &str, ssa: &BTreeMap<String, u32>) -> Option<SubgroupOperation> {
    if let Some(arguments) = dx_call_arguments(code, "@dx.op.waveActiveOp.") {
        let source = dx_ssa_argument(&arguments, 1, ssa);
        let op = match dx_int_argument(&arguments, 2)? {
            0 => SubgroupOp::Add,
            1 => SubgroupOp::Mul,
            2 => SubgroupOp::Min,
            3 => SubgroupOp::Max,
            _ => SubgroupOp::Other,
        };
        return Some(SubgroupOperation {
            op,
            source,
            lane: None,
        });
    }
    if let Some(arguments) = dx_call_arguments(code, "@dx.op.waveActiveBit.") {
        let source = dx_ssa_argument(&arguments, 1, ssa);
        let op = match dx_int_argument(&arguments, 2)? {
            0 => SubgroupOp::BitAnd,
            1 => SubgroupOp::BitOr,
            2 => SubgroupOp::BitXor,
            _ => SubgroupOp::Other,
        };
        return Some(SubgroupOperation {
            op,
            source,
            lane: None,
        });
    }
    if let Some(arguments) = dx_call_arguments(code, "@dx.op.waveReadLaneAt.") {
        return Some(SubgroupOperation {
            op: SubgroupOp::Shuffle,
            source: dx_ssa_argument(&arguments, 1, ssa),
            lane: dx_int_argument(&arguments, 2),
        });
    }
    if let Some(arguments) = dx_call_arguments(code, "@dx.op.waveReadLaneFirst.") {
        return Some(SubgroupOperation {
            op: SubgroupOp::Broadcast,
            source: dx_ssa_argument(&arguments, 1, ssa),
            lane: Some(0),
        });
    }
    if let Some(arguments) = dx_call_arguments(code, "@dx.op.waveAllTrue") {
        return Some(SubgroupOperation {
            op: SubgroupOp::All,
            source: dx_ssa_argument(&arguments, 1, ssa),
            lane: None,
        });
    }
    if let Some(arguments) = dx_call_arguments(code, "@dx.op.waveAnyTrue") {
        return Some(SubgroupOperation {
            op: SubgroupOp::Any,
            source: dx_ssa_argument(&arguments, 1, ssa),
            lane: None,
        });
    }
    if let Some(arguments) = dx_call_arguments(code, "@dx.op.waveActiveBallot") {
        return Some(SubgroupOperation {
            op: SubgroupOp::Ballot,
            source: dx_ssa_argument(&arguments, 1, ssa),
            lane: None,
        });
    }
    None
}

fn barrier_kind(code: &str) -> (BarrierKind, BarrierSignature) {
    let mode = code
        .find("@dx.op.barrier(")
        .and_then(|open| {
            let rest = &code[open + "@dx.op.barrier(".len()..];
            let close = rest.find(')')?;
            rest[..close]
                .split(',')
                .nth(1)
                .and_then(|argument| argument.split_whitespace().last())
                .and_then(|value| value.parse::<u32>().ok())
        })
        .unwrap_or(1);
    let kind = if mode & 1 != 0 {
        BarrierKind::Control
    } else {
        BarrierKind::Memory
    };
    (
        kind,
        BarrierSignature {
            execution_scope: None,
            memory_scope: None,
            semantics: mode,
        },
    )
}

fn append_trace_block(body: &mut Vec<String>, code: Vec<String>, index: &mut u32) -> String {
    let id = *index;
    *index += 1;
    body.push(format!(
        "  br i1 %tr.gm, label %tr.trace.{id}, label %tr.skip.{id}"
    ));
    body.push(format!("tr.trace.{id}:"));
    body.extend(code);
    body.push(format!("  br label %tr.skip.{id}"));
    body.push(format!("tr.skip.{id}:"));
    format!("%tr.skip.{id}")
}

fn is_terminator(trimmed: &str) -> bool {
    trimmed.starts_with("br ")
        || trimmed.starts_with("switch ")
        || trimmed.starts_with("unreachable")
        || trimmed == "ret"
        || trimmed.starts_with("ret ")
}

fn float_literal(value: f32) -> String {
    format!("0x{:016X}", f64::from(value).to_bits())
}

fn parse_type_defs(body: &[String]) -> BTreeMap<String, TypeDef> {
    let mut defs = BTreeMap::new();
    for line in body {
        if !line.starts_with('%') {
            continue;
        }
        let Some(index) = line.find(" = type ") else {
            continue;
        };
        let name = line[..index].to_owned();
        let rhs = line[index + 8..].trim();
        let definition = if rhs.starts_with('{') && rhs.ends_with('}') {
            let inner = &rhs[1..rhs.len() - 1];
            let fields = split_top_level(inner)
                .into_iter()
                .filter_map(|field| parse_type(&field).map(|(ty, _)| ty))
                .collect();
            TypeDef::Struct(fields)
        } else if rhs.starts_with('[')
            && let Some(inner) = rhs
                .strip_prefix('[')
                .and_then(|text| text.strip_suffix(']'))
            && let Some((count, element)) = inner.split_once(" x ")
            && let Ok(count) = count.trim().parse::<u64>()
            && let Some((element, _)) = parse_type(element.trim())
        {
            TypeDef::Array(element, count)
        } else {
            TypeDef::Unknown
        };
        defs.insert(name, definition);
    }
    defs
}

fn resolve_extract(
    ty: &IrType,
    indices: &[usize],
    defs: &BTreeMap<String, TypeDef>,
) -> Option<IrType> {
    let mut current = ty.clone();
    for &index in indices {
        current = match current {
            IrType::Named(name) => match defs.get(&name)? {
                TypeDef::Struct(fields) => fields.get(index)?.clone(),
                TypeDef::Array(element, count) => {
                    if (index as u64) < *count {
                        element.clone()
                    } else {
                        return None;
                    }
                }
                TypeDef::Unknown => return None,
            },
            _ => return None,
        };
    }
    Some(current)
}

fn parse_assignment(trimmed: &str) -> Option<(&str, &str)> {
    if !trimmed.starts_with('%') {
        return None;
    }
    let (result, rest) = trimmed.split_once(" = ")?;
    Some((result, rest))
}

fn signed_opcode(opcode: &str, predicate: Option<&str>) -> Signedness {
    match opcode {
        "sdiv" | "srem" | "ashr" | "sitofp" | "sext" | "fptosi" => Signedness::Signed,
        "udiv" | "urem" | "lshr" | "uitofp" | "zext" | "fptoui" => Signedness::Unsigned,
        "icmp" => match predicate {
            Some(predicate) if predicate.starts_with('s') => Signedness::Signed,
            Some(predicate) if predicate.starts_with('u') => Signedness::Unsigned,
            _ => Signedness::Default,
        },
        _ => Signedness::Default,
    }
}

fn skip_flags(mut rest: &str) -> &str {
    loop {
        let trimmed = rest.trim_start();
        let Some((word, after)) = trimmed.split_once(' ') else {
            return trimmed;
        };
        if matches!(
            word,
            "nuw"
                | "nsw"
                | "exact"
                | "fast"
                | "nnan"
                | "ninf"
                | "nsz"
                | "arcp"
                | "contract"
                | "afn"
                | "reassoc"
                | "disjoint"
                | "volatile"
                | "atomic"
                | "inbounds"
                | "inrange"
        ) {
            rest = after;
        } else {
            return trimmed;
        }
    }
}

fn classify_instruction(
    opcode: &str,
    rest: &str,
    defs: &BTreeMap<String, TypeDef>,
) -> Option<(IrType, Signedness)> {
    let binary = [
        "add", "sub", "mul", "udiv", "sdiv", "urem", "srem", "shl", "lshr", "ashr", "and", "or",
        "xor", "fadd", "fsub", "fmul", "fdiv", "frem", "fneg",
    ];
    if binary.contains(&opcode) {
        let (ty, _) = parse_type(skip_flags(rest))?;
        return Some((ty, signed_opcode(opcode, None)));
    }
    match opcode {
        "call" => {
            let body = rest.strip_prefix("tail ").unwrap_or(rest);
            let (ty, _) = parse_type(body)?;
            Some((ty, Signedness::Default))
        }
        "phi" => {
            let (ty, _) = parse_type(rest)?;
            Some((ty, Signedness::Default))
        }
        "load" | "freeze" => {
            let (ty, _) = parse_type(skip_flags(rest))?;
            Some((ty, Signedness::Default))
        }
        "select" => {
            let (_, after_condition_type) = parse_type(rest)?;
            let after_condition = after_condition_type.trim_start().split_once(',')?.1;
            let (ty, _) = parse_type(after_condition.trim_start())?;
            Some((ty, Signedness::Default))
        }
        "icmp" | "fcmp" => {
            let (predicate, _) = rest.trim_start().split_once(' ')?;
            Some((IrType::Bool, signed_opcode(opcode, Some(predicate))))
        }
        "bitcast" | "trunc" | "zext" | "sext" | "fptrunc" | "fpext" | "fptoui" | "fptosi"
        | "uitofp" | "sitofp" | "ptrtoint" | "inttoptr" | "addrspacecast" => {
            let target = rest.split_once(" to ")?.1;
            let (ty, _) = parse_type(target.trim_start())?;
            let unsigned = matches!(opcode, "zext" | "uitofp" | "fptoui");
            let signed = matches!(opcode, "sext" | "sitofp" | "fptosi");
            let signedness = if signed {
                Signedness::Signed
            } else if unsigned {
                Signedness::Unsigned
            } else {
                Signedness::Default
            };
            Some((ty, signedness))
        }
        "extractvalue" => {
            let (aggregate, remainder) = parse_type(rest)?;
            let (_, indices) = remainder.trim_start().split_once(',')?;
            let indices: Option<Vec<usize>> = indices
                .split(',')
                .map(|index| index.trim().parse::<usize>().ok())
                .collect();
            let resolved = resolve_extract(&aggregate, &indices?, defs)?;
            Some((resolved, Signedness::Default))
        }
        "extractelement" => {
            let (vector, _) = parse_type(rest)?;
            match vector {
                IrType::Vector(element, _) => Some((*element, Signedness::Default)),
                _ => None,
            }
        }
        "insertelement" => {
            let (vector, _) = parse_type(rest)?;
            Some((vector, Signedness::Default))
        }
        "atomicrmw" => {
            let (_, after) = skip_flags(rest).split_once(' ')?;
            let after = after.trim_start();
            let (ty, _) = parse_type(after)?;
            let ty = if matches!(ty, IrType::Pointer) {
                let (_, value) = after.split_once(',')?;
                parse_type(value.trim_start())?.0
            } else {
                ty
            };
            Some((ty, Signedness::Default))
        }
        _ => None,
    }
}

fn value_shape(ty: &IrType, signedness: Signedness) -> Option<(ScalarKind, u32)> {
    match ty {
        IrType::Bool => Some((ScalarKind::Bool, 1)),
        IrType::Half => Some((ScalarKind::Float16, 1)),
        IrType::BFloat => Some((ScalarKind::BFloat16, 1)),
        IrType::Int(16) => Some((
            if signedness == Signedness::Signed {
                ScalarKind::Int16
            } else {
                ScalarKind::Uint16
            },
            1,
        )),
        IrType::Int(32) => Some((
            if signedness == Signedness::Signed {
                ScalarKind::Int32
            } else {
                ScalarKind::Uint32
            },
            1,
        )),
        IrType::Int(64) => Some((
            if signedness == Signedness::Signed {
                ScalarKind::Int64
            } else {
                ScalarKind::Uint64
            },
            1,
        )),
        IrType::Float => Some((ScalarKind::Float32, 1)),
        IrType::Double => Some((ScalarKind::Float64, 1)),
        IrType::Vector(element, count) => {
            let (kind, components) = value_shape(element, signedness)?;
            if components != 1 || *count == 0 {
                return None;
            }
            let components = u32::try_from(*count).ok()?;
            (kind.words() * components <= MAX_PAYLOAD_WORDS).then_some((kind, components))
        }
        _ => None,
    }
}

pub(crate) struct Emitter<'a> {
    points: Vec<TracePoint>,
    ssa: BTreeMap<String, u32>,
    capacity: u32,
    counter_address: u32,
    type_defs: &'a BTreeMap<String, TypeDef>,
    debug: super::text::DxilDebug,
    workgroup: bool,
    barrier_sites: u32,
}

impl Emitter<'_> {
    fn instruction(&mut self, line: &str) -> Option<Vec<String>> {
        self.result_instruction(line)
            .or_else(|| self.store_output(line))
            .or_else(|| self.store_shared(line))
            .or_else(|| self.barrier(line))
    }

    fn result_instruction(&mut self, line: &str) -> Option<Vec<String>> {
        let trimmed = line.trim_start();
        if trimmed.starts_with(';')
            || trimmed.starts_with("tr.")
            || trimmed.starts_with("br ")
            || trimmed.starts_with("ret")
            || trimmed.starts_with("switch ")
            || trimmed.starts_with("unreachable")
        {
            return None;
        }
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        let code = crate::debug::strip_debug_attachment(code);
        let code = code.trim_end();
        let (result, rhs) = parse_assignment(code)?;
        let (opcode, rest) = rhs.trim_start().split_once(' ')?;
        let (ty, signedness) = classify_instruction(opcode, rest, self.type_defs)?;
        let (kind, components) = value_shape(&ty, signedness)?;
        let point = u32::try_from(self.points.len()).ok()?;
        let shared = code.contains("addrspace(3)");
        let (memory, access) = if opcode == "atomicrmw" && shared && self.workgroup {
            (TraceMemory::Workgroup, TraceAccess::Atomic)
        } else if opcode == "load" && shared && self.workgroup {
            (TraceMemory::Workgroup, TraceAccess::Read)
        } else if opcode == "atomicrmw" {
            (TraceMemory::Register, TraceAccess::Atomic)
        } else {
            (TraceMemory::Register, TraceAccess::Value)
        };
        let role = if code.contains("@dx.op.waveGetLaneIndex") {
            TraceRole::SubgroupLane
        } else {
            TraceRole::Value
        };
        let subgroup = if code.contains("@dx.op.wave") {
            wave_operation(code, &self.ssa)
        } else {
            None
        };
        let mut lines = Vec::new();
        let mut words = Vec::new();
        self.convert_value(&mut lines, &mut words, point, result, &ty, kind, components)?;
        self.emit_record(&mut lines, &words, point)?;
        self.points.push(TracePoint {
            result_id: point,
            instruction: code.to_owned(),
            kind,
            components,
            memory,
            access,
            role,
            subgroup,
            source: self.debug.location(line),
        });
        self.ssa.insert(result.to_owned(), point);
        Some(lines)
    }

    fn store_output(&mut self, line: &str) -> Option<Vec<String>> {
        let trimmed = line.trim_start();
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        let code = crate::debug::strip_debug_attachment(code);
        let code = code.trim_end();
        let rest = code.strip_prefix("call void @")?;
        let (callee, args) = rest.split_once('(')?;
        callee.strip_prefix("dx.op.storeOutput.")?;
        let args = args.strip_suffix(')')?.trim();
        let arguments = split_top_level(args);
        let (ty, remainder) = parse_type(arguments.last()?.trim())?;
        let value = remainder.trim();
        if value.is_empty() {
            return None;
        }
        let (kind, components) = value_shape(&ty, Signedness::Default)?;
        let point = u32::try_from(self.points.len()).ok()?;
        let mut lines = Vec::new();
        let mut words = Vec::new();
        self.convert_value(&mut lines, &mut words, point, value, &ty, kind, components)?;
        self.emit_record(&mut lines, &words, point)?;
        self.points.push(TracePoint {
            result_id: point,
            instruction: code.to_owned(),
            kind,
            components,
            memory: TraceMemory::Output,
            access: TraceAccess::Write,
            role: TraceRole::Value,
            subgroup: None,
            source: self.debug.location(line),
        });
        Some(lines)
    }

    fn store_shared(&mut self, line: &str) -> Option<Vec<String>> {
        if !self.workgroup {
            return None;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with(';') {
            return None;
        }
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        let code = crate::debug::strip_debug_attachment(code);
        let code = code.trim_end();
        let rest = code.strip_prefix("store ")?;
        let fields = split_top_level(rest);
        let pointer = fields.get(1)?;
        if !pointer.contains("addrspace(3)") {
            return None;
        }
        let (ty, remainder) = parse_type(fields.first()?.trim())?;
        let value = remainder.trim();
        if value.is_empty() {
            return None;
        }
        let (kind, components) = value_shape(&ty, Signedness::Default)?;
        let point = u32::try_from(self.points.len()).ok()?;
        let mut lines = Vec::new();
        let mut words = Vec::new();
        self.convert_value(&mut lines, &mut words, point, value, &ty, kind, components)?;
        self.emit_record(&mut lines, &words, point)?;
        self.points.push(TracePoint {
            result_id: point,
            instruction: code.to_owned(),
            kind,
            components,
            memory: TraceMemory::Workgroup,
            access: TraceAccess::Write,
            role: TraceRole::Value,
            subgroup: None,
            source: self.debug.location(line),
        });
        Some(lines)
    }

    fn barrier(&mut self, line: &str) -> Option<Vec<String>> {
        if !self.workgroup {
            return None;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with(';') {
            return None;
        }
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        let code = crate::debug::strip_debug_attachment(code);
        if !code.contains("@dx.op.barrier(") {
            return None;
        }
        let (kind, signature) = barrier_kind(&code);
        let site = self.barrier_sites;
        self.barrier_sites += 1;
        let mut lines = vec![
            format!(
                "  %tr.bslot{site} = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 {}, i32 undef, i32 undef, i32 1)",
                self.counter_address
            ),
            format!(
                "  %tr.bcmp{site} = icmp ult i32 %tr.bslot{site}, {}",
                self.capacity
            ),
            format!(
                "  %tr.bcl{site} = select i1 %tr.bcmp{site}, i32 %tr.bslot{site}, i32 {}",
                self.capacity
            ),
            format!("  %tr.bbase{site} = shl i32 %tr.bcl{site}, 6"),
            format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.bbase{site}, i32 undef, i32 {}, i32 undef, i32 undef, i32 undef, i8 1)",
                BARRIER_TAG as i32
            ),
        ];
        if self.workgroup {
            lines.push(format!("  %tr.bw{site} = add i32 %tr.bbase{site}, 4"));
            lines.push(format!("  %tr.biv{site} = add i32 %tr.ginv, 1"));
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.bw{site}, i32 undef, i32 %tr.biv{site}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
            lines.push(format!("  %tr.bkw{site} = add i32 %tr.bbase{site}, 8"));
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.bkw{site}, i32 undef, i32 {}, i32 undef, i32 undef, i32 undef, i8 1)",
                kind.wire() as i32
            ));
            let execution = signature
                .execution_scope
                .map_or(0, |scope| scope.wrapping_add(1));
            let memory = signature
                .memory_scope
                .map_or(0, |scope| scope.wrapping_add(1));
            for (index, value) in [execution, memory, signature.semantics]
                .into_iter()
                .enumerate()
            {
                let name = format!("%tr.bs{site}_{index}");
                let offset = 12 + index * 4;
                lines.push(format!("  {name} = add i32 %tr.bbase{site}, {offset}"));
                lines.push(format!(
                    "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 {name}, i32 undef, i32 {value}, i32 undef, i32 undef, i32 undef, i8 1)"
                ));
            }
        }
        Some(lines)
    }

    fn emit_record(&self, lines: &mut Vec<String>, words: &[String], point: u32) -> Option<()> {
        if u32::try_from(words.len()).ok()? > MAX_PAYLOAD_WORDS {
            return None;
        }
        lines.push(format!(
            "  %tr.slot{point} = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 {}, i32 undef, i32 undef, i32 1)",
            self.counter_address
        ));
        lines.push(format!(
            "  %tr.cmp{point} = icmp ult i32 %tr.slot{point}, {}",
            self.capacity
        ));
        lines.push(format!(
            "  %tr.cl{point} = select i1 %tr.cmp{point}, i32 %tr.slot{point}, i32 {}",
            self.capacity
        ));
        lines.push(format!("  %tr.base{point} = shl i32 %tr.cl{point}, 6"));
        lines.push(format!(
            "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.base{point}, i32 undef, i32 {point}, i32 undef, i32 undef, i32 undef, i8 1)"
        ));
        if self.workgroup {
            lines.push(format!("  %tr.iw{point} = add i32 %tr.base{point}, 4"));
            lines.push(format!("  %tr.iv{point} = add i32 %tr.ginv, 1"));
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.iw{point}, i32 undef, i32 %tr.iv{point}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        }
        for (index, word) in words.iter().enumerate() {
            let offset = PAYLOAD_WORD * 4 + 4 * index as u32;
            lines.push(format!(
                "  %tr.a{point}_{index} = add i32 %tr.base{point}, {offset}"
            ));
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.a{point}_{index}, i32 undef, i32 {word}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        }
        Some(())
    }

    fn convert_value(
        &self,
        lines: &mut Vec<String>,
        words: &mut Vec<String>,
        point: u32,
        value: &str,
        ty: &IrType,
        kind: ScalarKind,
        components: u32,
    ) -> Option<()> {
        match ty {
            IrType::Vector(element, count) => {
                let rendered = ty.render();
                if u32::try_from(*count).ok()? != components {
                    return None;
                }
                for component in 0..components {
                    let name = format!("%tr.e{point}_{component}");
                    lines.push(format!(
                        "  {name} = extractelement {rendered} {value}, i32 {component}"
                    ));
                    self.convert_scalar(lines, words, point, component, &name, element, kind)?;
                }
                Some(())
            }
            _ => self.convert_scalar(lines, words, point, 0, value, ty, kind),
        }
    }

    fn convert_scalar(
        &self,
        lines: &mut Vec<String>,
        words: &mut Vec<String>,
        point: u32,
        component: u32,
        value: &str,
        ty: &IrType,
        kind: ScalarKind,
    ) -> Option<()> {
        match (ty, kind) {
            (IrType::Int(32), _) => {
                if value.starts_with('%') {
                    words.push(value.to_owned());
                } else {
                    let literal = value.parse::<i32>().ok()?;
                    words.push(literal.to_string());
                }
            }
            (IrType::Bool, _) => {
                if let Some(literal) = boolean_literal(value) {
                    words.push(literal.to_owned());
                } else {
                    let name = format!("%tr.z{point}_{component}");
                    lines.push(format!("  {name} = zext i1 {value} to i32"));
                    words.push(name);
                }
            }
            (IrType::Int(16), ScalarKind::Int16) => {
                if value.starts_with('%') {
                    let name = format!("%tr.s{point}_{component}");
                    lines.push(format!("  {name} = sext i16 {value} to i32"));
                    words.push(name);
                } else {
                    let literal = value.parse::<i16>().ok()?;
                    words.push(i32::from(literal).to_string());
                }
            }
            (IrType::Int(16), ScalarKind::Uint16) => {
                if value.starts_with('%') {
                    let name = format!("%tr.z{point}_{component}");
                    lines.push(format!("  {name} = zext i16 {value} to i32"));
                    words.push(name);
                } else {
                    let literal = value.parse::<u16>().ok()?;
                    words.push(i32::from(literal).to_string());
                }
            }
            (IrType::Half, _) => {
                if value.starts_with('%') {
                    let float = format!("%tr.h{point}_{component}");
                    let bits = format!("%tr.f{point}_{component}");
                    lines.push(format!("  {float} = fpext half {value} to float"));
                    lines.push(format!("  {bits} = bitcast float {float} to i32"));
                    words.push(bits);
                } else {
                    let bits = half_literal(value)?.to_bits() as i32;
                    words.push(bits.to_string());
                }
            }
            (IrType::BFloat, _) => {
                if value.starts_with('%') {
                    let narrow = format!("%tr.b{point}_{component}");
                    let wide = format!("%tr.z{point}_{component}");
                    let bits = format!("%tr.f{point}_{component}");
                    lines.push(format!("  {narrow} = bitcast bfloat {value} to i16"));
                    lines.push(format!("  {wide} = zext i16 {narrow} to i32"));
                    lines.push(format!("  {bits} = shl i32 {wide}, 16"));
                    words.push(bits);
                } else {
                    let hex = value.strip_prefix("0xR")?;
                    let bits = u16::from_str_radix(hex, 16).ok()? as i32;
                    words.push((bits << 16).to_string());
                }
            }
            (IrType::Float, _) => {
                if value.starts_with('%') {
                    let name = format!("%tr.f{point}_{component}");
                    lines.push(format!("  {name} = bitcast float {value} to i32"));
                    words.push(name);
                } else {
                    let bits = value.parse::<f32>().ok()?.to_bits() as i32;
                    words.push(bits.to_string());
                }
            }
            (IrType::Int(64), _) => {
                if value.starts_with('%') {
                    let low = format!("%tr.lo{point}_{component}");
                    let shifted = format!("%tr.sh{point}_{component}");
                    let high = format!("%tr.hi{point}_{component}");
                    lines.push(format!("  {low} = trunc i64 {value} to i32"));
                    lines.push(format!("  {shifted} = lshr i64 {value}, 32"));
                    lines.push(format!("  {high} = trunc i64 {shifted} to i32"));
                    words.push(low);
                    words.push(high);
                } else {
                    let bits = value.parse::<i64>().ok()? as u64;
                    words.push((bits as u32 as i32).to_string());
                    words.push(((bits >> 32) as u32 as i32).to_string());
                }
            }
            (IrType::Double, _) => {
                if value.starts_with('%') {
                    let bits = format!("%tr.d{point}_{component}");
                    lines.push(format!("  {bits} = bitcast double {value} to i64"));
                    let low = format!("%tr.lo{point}_{component}");
                    let shifted = format!("%tr.sh{point}_{component}");
                    let high = format!("%tr.hi{point}_{component}");
                    lines.push(format!("  {low} = trunc i64 {bits} to i32"));
                    lines.push(format!("  {shifted} = lshr i64 {bits}, 32"));
                    lines.push(format!("  {high} = trunc i64 {shifted} to i32"));
                    words.push(low);
                    words.push(high);
                } else {
                    let bits = value.parse::<f64>().ok()?.to_bits();
                    words.push((bits as u32 as i32).to_string());
                    words.push(((bits >> 32) as u32 as i32).to_string());
                }
            }
            _ => return None,
        }
        Some(())
    }
}

fn boolean_literal(value: &str) -> Option<&'static str> {
    match value {
        "true" => Some("1"),
        "false" => Some("0"),
        _ => None,
    }
}

fn half_literal(value: &str) -> Option<f32> {
    let hex = value.strip_prefix("0xH")?;
    let bits = u16::from_str_radix(hex, 16).ok()?;
    Some(crate::printf::half_to_float(bits))
}

impl ModuleText {
    pub(crate) fn ensure_shader_flags(&mut self, entry_node: u32, scope: TraceScope) -> Result<()> {
        let mut required = 1u64 << 4;
        if !self.is_library()
            && matches!(
                scope,
                TraceScope::Invocation(
                    Invocation::Vertex { .. }
                        | Invocation::Geometry { .. }
                        | Invocation::TessellationControl { .. }
                        | Invocation::TessellationEvaluation { .. }
                )
            )
        {
            required |= 1u64 << 16;
        }
        let (major, minor) = self.shader_model();
        if major > 6 || (major == 6 && minor >= 7) {
            required |= 1u64 << 33;
        }
        self.ensure_entry_flags(entry_node, required)?;
        if self.is_library() {
            for node in self.entry_node_ids()? {
                let fields = self.entry_fields(node)?;
                if fields.first().is_some_and(|field| field.trim() == "null") {
                    self.ensure_entry_flags(node, required)?;
                    break;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn build_guard(
        &mut self,
        entry_node: u32,
        scope: TraceScope,
    ) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        let mut conditions = Vec::new();
        match scope {
            TraceScope::Workgroup { workgroup } => {
                self.ensure_declaration(
                    "declare i32 @dx.op.groupId.i32(i32, i32)",
                    "nounwind readnone",
                );
                self.ensure_declaration(
                    "declare i32 @dx.op.flattenedThreadIdInGroup.i32(i32)",
                    "nounwind readnone",
                );
                for (component, target) in workgroup.into_iter().enumerate() {
                    lines.push(format!(
                        "  %tr.g{component} = call i32 @dx.op.groupId.i32(i32 94, i32 {component})"
                    ));
                    let name = format!("%tr.c{component}");
                    lines.push(format!("  {name} = icmp eq i32 %tr.g{component}, {target}"));
                    conditions.push(name);
                }
                lines.push(
                    "  %tr.inv = call i32 @dx.op.flattenedThreadIdInGroup.i32(i32 96)".to_owned(),
                );
            }
            TraceScope::Invocation(invocation) => match invocation {
                Invocation::Object { .. } | Invocation::Tile { .. } => {
                    return Err(Error::DxilUnsupported(format!(
                        "stage {} cannot be traced through DXIL",
                        invocation.stage().name()
                    )));
                }
                Invocation::Compute { x, y, z }
                | Invocation::Task { x, y, z }
                | Invocation::Mesh { x, y, z } => {
                    self.ensure_declaration(
                        "declare i32 @dx.op.threadId.i32(i32, i32)",
                        "nounwind readnone",
                    );
                    lines.push("  %tr.tx = call i32 @dx.op.threadId.i32(i32 93, i32 0)".to_owned());
                    lines.push("  %tr.ty = call i32 @dx.op.threadId.i32(i32 93, i32 1)".to_owned());
                    lines.push("  %tr.tz = call i32 @dx.op.threadId.i32(i32 93, i32 2)".to_owned());
                    for (index, (register, target)) in [("%tr.tx", x), ("%tr.ty", y), ("%tr.tz", z)]
                        .into_iter()
                        .enumerate()
                    {
                        let name = format!("%tr.c{index}");
                        lines.push(format!("  {name} = icmp eq i32 {register}, {target}"));
                        conditions.push(name);
                    }
                }
                Invocation::Fragment { x, y } => {
                    self.ensure_declaration(
                        "declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32)",
                        "nounwind readnone",
                    );
                    let sig = self.ensure_signature_element(
                        entry_node,
                        "SV_Position",
                        &[
                            "i32 {id}",
                            "!\"SV_Position\"",
                            "i8 9",
                            "i8 3",
                            "!{shared}",
                            "i8 4",
                            "i32 1",
                            "i8 4",
                            "i8 {row}",
                            "i8 0",
                            "!{usage}",
                        ],
                        3,
                    )?;
                    lines.push(format!(
                    "  %tr.px = call float @dx.op.loadInput.f32(i32 4, i32 {sig}, i32 0, i8 0, i32 undef)"
                ));
                    lines.push(format!(
                    "  %tr.py = call float @dx.op.loadInput.f32(i32 4, i32 {sig}, i32 0, i8 1, i32 undef)"
                ));
                    let x0 = float_literal(x as f32);
                    let x1 = float_literal(x as f32 + 1.0);
                    let y0 = float_literal(y as f32);
                    let y1 = float_literal(y as f32 + 1.0);
                    lines.push(format!("  %tr.c0 = fcmp oge float %tr.px, {x0}"));
                    lines.push(format!("  %tr.c1 = fcmp olt float %tr.px, {x1}"));
                    lines.push(format!("  %tr.c2 = fcmp oge float %tr.py, {y0}"));
                    lines.push(format!("  %tr.c3 = fcmp olt float %tr.py, {y1}"));
                    conditions.extend(["%tr.c0", "%tr.c1", "%tr.c2", "%tr.c3"].map(str::to_owned));
                }
                Invocation::Vertex { vertex, instance } => {
                    self.ensure_declaration(
                        "declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32)",
                        "nounwind readnone",
                    );
                    let vertex_sig = self.ensure_signature_element(
                        entry_node,
                        "SV_VertexID",
                        &[
                            "i32 {id}",
                            "!\"SV_VertexID\"",
                            "i8 5",
                            "i8 1",
                            "!{shared}",
                            "i8 0",
                            "i32 1",
                            "i8 1",
                            "i8 {row}",
                            "i8 0",
                            "!{usage}",
                        ],
                        1,
                    )?;
                    let instance_sig = self.ensure_signature_element(
                        entry_node,
                        "SV_InstanceID",
                        &[
                            "i32 {id}",
                            "!\"SV_InstanceID\"",
                            "i8 5",
                            "i8 2",
                            "!{shared}",
                            "i8 0",
                            "i32 1",
                            "i8 1",
                            "i8 {row}",
                            "i8 0",
                            "!{usage}",
                        ],
                        1,
                    )?;
                    lines.push(format!(
                    "  %tr.vid = call i32 @dx.op.loadInput.i32(i32 4, i32 {vertex_sig}, i32 0, i8 0, i32 undef)"
                ));
                    lines.push(format!(
                    "  %tr.iid = call i32 @dx.op.loadInput.i32(i32 4, i32 {instance_sig}, i32 0, i8 0, i32 undef)"
                ));
                    lines.push(format!("  %tr.c0 = icmp eq i32 %tr.vid, {vertex}"));
                    lines.push(format!("  %tr.c1 = icmp eq i32 %tr.iid, {instance}"));
                    conditions.extend(["%tr.c0", "%tr.c1"].map(str::to_owned));
                }
                Invocation::Geometry {
                    primitive,
                    invocation,
                } => {
                    self.ensure_declaration(
                        "declare i32 @dx.op.primitiveID.i32(i32)",
                        "nounwind readnone",
                    );
                    self.ensure_declaration(
                        "declare i32 @dx.op.gsInstanceID.i32(i32)",
                        "nounwind readnone",
                    );
                    lines.push("  %tr.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
                    lines.push("  %tr.gid = call i32 @dx.op.gsInstanceID.i32(i32 100)".to_owned());
                    lines.push(format!("  %tr.c0 = icmp eq i32 %tr.pid, {primitive}"));
                    lines.push(format!("  %tr.c1 = icmp eq i32 %tr.gid, {invocation}"));
                    conditions.extend(["%tr.c0", "%tr.c1"].map(str::to_owned));
                }
                Invocation::TessellationControl { patch, vertex } => {
                    self.ensure_declaration(
                        "declare i32 @dx.op.primitiveID.i32(i32)",
                        "nounwind readnone",
                    );
                    self.ensure_declaration(
                        "declare i32 @dx.op.outputControlPointID.i32(i32)",
                        "nounwind readnone",
                    );
                    lines.push("  %tr.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
                    lines.push(
                        "  %tr.cid = call i32 @dx.op.outputControlPointID.i32(i32 107)".to_owned(),
                    );
                    lines.push(format!("  %tr.c0 = icmp eq i32 %tr.pid, {patch}"));
                    lines.push(format!("  %tr.c1 = icmp eq i32 %tr.cid, {vertex}"));
                    conditions.extend(["%tr.c0", "%tr.c1"].map(str::to_owned));
                }
                Invocation::TessellationEvaluation { patch, coord } => {
                    self.ensure_declaration(
                        "declare i32 @dx.op.primitiveID.i32(i32)",
                        "nounwind readnone",
                    );
                    self.ensure_declaration(
                        "declare float @dx.op.domainLocation.f32(i32, i8)",
                        "nounwind readnone",
                    );
                    lines.push("  %tr.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
                    lines.push(format!("  %tr.c0 = icmp eq i32 %tr.pid, {patch}"));
                    conditions.push("%tr.c0".to_owned());
                    for (component, target) in coord.into_iter().enumerate() {
                        lines.push(format!(
                        "  %tr.d{component} = call float @dx.op.domainLocation.f32(i32 105, i8 {component})"
                    ));
                        let lower = float_literal(target - 1.0e-6f32);
                        let upper = float_literal(target + 1.0e-6f32);
                        let low_compare = format!("%tr.cl{component}");
                        let high_compare = format!("%tr.ch{component}");
                        let match_name = format!("%tr.cm{component}");
                        lines.push(format!(
                            "  {low_compare} = fcmp oge float %tr.d{component}, {lower}"
                        ));
                        lines.push(format!(
                            "  {high_compare} = fcmp ole float %tr.d{component}, {upper}"
                        ));
                        lines.push(format!(
                            "  {match_name} = and i1 {low_compare}, {high_compare}"
                        ));
                        conditions.push(match_name);
                    }
                }
                Invocation::Ray { x, y, z, .. } => {
                    self.ensure_declaration(
                        "declare i32 @dx.op.dispatchRaysIndex.i32(i32, i8)",
                        "nounwind readnone",
                    );
                    for (component, target) in [x, y, z].into_iter().enumerate() {
                        lines.push(format!(
                        "  %tr.r{component} = call i32 @dx.op.dispatchRaysIndex.i32(i32 145, i8 {component})"
                    ));
                        let name = format!("%tr.c{component}");
                        lines.push(format!("  {name} = icmp eq i32 %tr.r{component}, {target}"));
                        conditions.push(name);
                    }
                }
            },
        }
        let mut current = conditions
            .first()
            .cloned()
            .ok_or(Error::DxilMalformed("invocation guard has no condition"))?;
        for (index, condition) in conditions.iter().enumerate().skip(1) {
            let name = if index + 1 == conditions.len() {
                "%tr.m".to_owned()
            } else {
                format!("%tr.m{index}")
            };
            lines.push(format!("  {name} = and i1 {current}, {condition}"));
            current = name;
        }
        if conditions.len() == 1 {
            lines.push(format!("  %tr.m = and i1 {current}, {current}"));
        }
        for line in &mut lines {
            *line = line.replace("%tr.", "%tr.g");
        }
        Ok(lines)
    }

    pub(crate) fn transform_function(
        &mut self,
        symbol: &str,
        handle: &[String],
        guard: &[String],
        emitter: &mut Emitter<'_>,
    ) -> Result<()> {
        let start = self
            .body
            .iter()
            .position(|line| {
                line.starts_with("define ")
                    && function_definition_symbol(line).is_some_and(|name| name == symbol)
            })
            .ok_or_else(|| {
                Error::DxilUnsupported(format!("entry function @{symbol} has no definition"))
            })?;
        if !self.body[start].starts_with("define void ") {
            return Err(Error::DxilUnsupported(
                "DXIL entry function must return void".to_owned(),
            ));
        }
        let end = self.body[start + 1..]
            .iter()
            .position(|line| line.trim() == "}")
            .map(|offset| start + 1 + offset)
            .ok_or(Error::DxilMalformed("unterminated function definition"))?;
        let original: Vec<String> = self.body[start + 1..end].to_vec();
        let mut body = Vec::new();
        let mut code = Vec::new();
        for line in original {
            let trimmed = line.trim_start();
            if trimmed.starts_with('%')
                && trimmed
                    .split_once(" = ")
                    .is_some_and(|(_, rest)| rest.starts_with("alloca "))
            {
                body.push(line);
            } else {
                code.push(line);
            }
        }
        body.extend(handle.iter().cloned());
        body.extend(guard.iter().cloned());
        let mut trace_blocks = 0u32;
        let mut pending = Vec::new();
        let mut block_label = Some("0".to_owned());
        let mut split_predecessors = Vec::new();
        for line in code {
            let trimmed = line.trim_start();
            if let Some(number) = super::text::label_comment_number(trimmed) {
                body.push(line);
                block_label = Some(number.to_string());
                continue;
            }
            if is_terminator(trimmed) {
                if !pending.is_empty() {
                    let label = append_trace_block(
                        &mut body,
                        std::mem::take(&mut pending),
                        &mut trace_blocks,
                    );
                    if let Some(old) = &block_label {
                        split_predecessors.push((old.clone(), label));
                    }
                }
                body.push(line);
                continue;
            }
            body.push(line.clone());
            if let Some(code) = emitter.instruction(&line) {
                pending.extend(code);
            }
        }
        if !pending.is_empty() {
            let label = append_trace_block(&mut body, pending, &mut trace_blocks);
            if let Some(old) = block_label {
                split_predecessors.push((old, label));
            }
        }
        for line in &mut body {
            let trimmed = line.trim_start();
            if trimmed.starts_with('%')
                && trimmed
                    .split_once(" = ")
                    .is_some_and(|(_, rest)| rest.starts_with("phi "))
            {
                for (old, new) in &split_predecessors {
                    *line = line
                        .replace(&format!(", %{old} ]"), &format!(", {new} ]"))
                        .replace(&format!(", %{old}]"), &format!(", {new}]"));
                }
            }
        }
        let mapping = super::text::renumber_body(&mut body);
        if mapping.iter().any(|(old, new)| old != new) {
            for point in &mut emitter.points {
                point.instruction = super::text::renumber_numbers(&point.instruction, &mapping);
            }
        }
        self.body.splice(start + 1..end, body);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPUTE_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.RWByteAddressBuffer = type { i32 }

define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 0, i32 0, i1 false)
  %2 = call i32 @dx.op.threadId.i32(i32 93, i32 0)
  %3 = mul i32 %2, 3
  %4 = add i32 %3, 7
  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %1, i32 0, i32 undef, i32 %4, i32 undef, i32 undef, i32 undef, i8 1)
  ret void
}

declare i32 @dx.op.threadId.i32(i32, i32) #0
declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #1
declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8) #2

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind readonly }
attributes #2 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!2}
!dx.resources = !{!3}
!dx.entryPoints = !{!7}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{!"cs", i32 6, i32 0}
!3 = !{null, !4, null, null}
!4 = !{!5}
!5 = !{i32 0, %struct.RWByteAddressBuffer* undef, !"", i32 0, i32 0, i32 1, i32 11, i1 false, i1 false, i1 false, null}
!6 = !{i32 0, i64 16, i32 4}
!7 = !{void ()* @main, !"main", null, !3, !6}
"#;

    #[test]
    fn trace_points_carry_dxil_debug_locations_without_metadata_suffix() {
        let ir = COMPUTE_IR
            .replace(
                "  %3 = mul i32 %2, 3",
                "  %3 = mul i32 %2, 3, !dbg !20  ; mul",
            )
            .replace(
                "!7 = !{void ()* @main, !\"main\", null, !3, !6}",
                "!7 = !{void ()* @main, !\"main\", null, !3, !6}\n\
                 !8 = !DIFile(filename: \"shader.hlsl\", directory: \"shaders\")\n\
                 !9 = !DISubprogram(name: \"main\", file: !8, line: 1)\n\
                 !20 = !DILocation(line: 22, column: 5, scope: !9)",
            );
        let result = instrument(&ir, Invocation::Compute { x: 1, y: 2, z: 0 }, 8, 1 << 7)
            .expect("instrumented");
        assert_eq!(result.points.len(), 3);
        assert_eq!(result.points[1].instruction, "%3 = mul i32 %2, 3");
        assert_eq!(
            result.points[1].source,
            Some(crate::debug::SourceLocation::new(
                Some("shaders/shader.hlsl".to_owned()),
                22,
                5
            ))
        );
        assert_eq!(result.points[0].source, None);
    }

    #[test]
    fn instruments_bfloat_values_as_float32_bits() {
        let ir = COMPUTE_IR.replace(
            "  %3 = mul i32 %2, 3",
            "  %bf = fptrunc float 1.000000e+00 to bfloat\n  %3 = mul i32 %2, 3",
        );
        let result = instrument(&ir, Invocation::Compute { x: 1, y: 2, z: 0 }, 8, 1 << 7)
            .expect("bfloat shader instruments");
        assert!(
            result
                .points
                .iter()
                .any(|point| point.kind == ScalarKind::BFloat16),
            "{:?}",
            result.points
        );
        assert!(result.ir.contains("bitcast bfloat %bf to i16"));
        assert!(result.ir.contains("zext i16"));
        assert!(result.ir.contains("shl i32"));
    }

    #[test]
    fn instruments_dxil_compute_values_and_reserves_uav() {
        let result = instrument(
            COMPUTE_IR,
            Invocation::Compute { x: 1, y: 2, z: 0 },
            8,
            1 << 7,
        )
        .expect("instrumented");
        assert_eq!(result.uav_slot, 6);
        assert_eq!(result.capacity, 8);
        assert_eq!(result.buffer_bytes, 10 * 64);
        assert_eq!(result.counter_offset, 9 * 64);
        assert!(
            result
                .ir
                .contains("%tr.h = call %dx.types.Handle @dx.op.createHandle")
        );
        assert!(!result.ir.contains("tr.reject:"));
        assert!(!result.ir.contains("%tr.body:"));
        assert!(
            result
                .ir
                .contains("br i1 %tr.gm, label %tr.trace.0, label %tr.skip.0")
        );
        assert!(result.ir.contains("tr.trace.0:"));
        assert!(result.ir.contains("!\"\""));
        assert!(result.ir.contains("i32 6"));
        assert_eq!(result.points.len(), 3);
        assert_eq!(result.points[0].kind, ScalarKind::Uint32);
        assert_eq!(result.points[1].kind, ScalarKind::Uint32);
        assert_eq!(result.points[1].instruction, "%3 = mul i32 %2, 3");
        assert_eq!(result.points[2].instruction, "%4 = add i32 %3, 7");
        assert!(result.ir.contains("atomicBinOp.i32(i32 78"));
    }

    #[test]
    fn instruments_branchy_task_shader_without_skipping_dispatch_flow() {
        let body = r#"define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 0, i32 0, i1 false)
  %2 = call i32 @dx.op.threadId.i32(i32 93, i32 0)
  %3 = icmp eq i32 %2, 0
  br i1 %3, label %4, label %6

; <label>:4                                       ; preds = %0
  %5 = add i32 %2, 1
  br label %8

; <label>:6                                       ; preds = %0
  %7 = add i32 %2, 2
  br label %8

; <label>:8                                       ; preds = %6, %4
  %9 = phi i32 [ %5, %4 ], [ %7, %6 ]
  %10 = add i32 %9, 3
  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %1, i32 0, i32 undef, i32 %10, i32 undef, i32 undef, i32 undef, i8 1)
  ret void
}"#;
        let original = COMPUTE_IR
            .split_once("define void @main() {")
            .expect("function")
            .1
            .split_once("}\n")
            .expect("function end")
            .0;
        let original = format!("define void @main() {{{original}}}");
        let ir = COMPUTE_IR
            .replace(&original, body)
            .replace("!\"cs\", i32 6, i32 0", "!\"as\", i32 6, i32 6");
        let result = instrument(&ir, Invocation::Task { x: 1, y: 0, z: 0 }, 8, 0)
            .expect("instrumented task shader");
        assert!(!result.ir.contains("tr.reject:"));
        assert!(result.ir.contains("; <label>:4"));
        assert!(result.ir.contains("%9 = phi i32 [ %5, %tr.skip.1 ]"));
        assert!(result.ir.contains("[ %7, %tr.skip.2 ]"));
        assert!(result.ir.contains("tr.trace.0:"));
        assert!(result.ir.contains("tr.trace.3:"));
        assert!(
            result
                .points
                .iter()
                .any(|point| { point.instruction == "%10 = add i32 %9, 3" })
        );
    }

    #[test]
    fn instruments_mesh_and_task_dispatch_invocations() {
        for (profile, invocation) in [
            (
                "!\"ms\", i32 6, i32 6",
                Invocation::Mesh { x: 2, y: 3, z: 0 },
            ),
            (
                "!\"as\", i32 6, i32 6",
                Invocation::Task { x: 4, y: 5, z: 1 },
            ),
        ] {
            let ir = COMPUTE_IR.replace("!\"cs\", i32 6, i32 0", profile);
            let result = instrument(&ir, invocation, 8, 0).expect("instrumented dispatch shader");
            assert!(result.points.len() >= 2);
            assert!(result.ir.contains("dx.op.threadId.i32(i32 93, i32 0)"));
            assert!(result.ir.contains("dx.op.threadId.i32(i32 93, i32 1)"));
            assert!(result.ir.contains("dx.op.threadId.i32(i32 93, i32 2)"));
            assert!(result.ir.contains("%tr.gm = and i1"));
        }
    }

    #[test]
    fn rejects_invalid_capacity_and_unused_metadata() {
        assert!(matches!(
            instrument(COMPUTE_IR, Invocation::Compute { x: 0, y: 0, z: 0 }, 0, 0),
            Err(Error::TraceCapacity { .. })
        ));
        assert!(matches!(
            instrument(
                "target datalayout = \"\"\n",
                Invocation::Compute { x: 0, y: 0, z: 0 },
                8,
                0
            ),
            Err(Error::DxilMalformed(_))
        ));
    }

    const FRAGMENT_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.RWByteAddressBuffer = type { i32 }

define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 0, i32 0, i1 false)
  %2 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %2)
  ret void
}

declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32) #0
declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #1
declare void @dx.op.storeOutput.f32(i32, i32, i32, i8, float) #2

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind readonly }
attributes #2 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!3}
!dx.resources = !{!4}
!dx.entryPoints = !{!8}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 3}
!3 = !{!"ps", i32 6, i32 7}
!4 = !{null, !5, null, null}
!5 = !{!6}
!6 = !{i32 0, %struct.RWByteAddressBuffer* undef, !"", i32 0, i32 0, i32 1, i32 11, i1 false, i1 false, i1 false, null}
!8 = !{void ()* @main, !"main", !9, !4, !17}
!9 = !{!10, !14, null}
!10 = !{!11}
!11 = !{i32 0, !"TEXCOORD", i8 9, i8 0, !12, i8 2, i32 1, i8 2, i8 0, i8 0, !13}
!12 = !{i32 0}
!13 = !{i32 3, i32 3}
!14 = !{!15}
!15 = !{i32 0, !"SV_Target", i8 9, i8 16, !12, i8 0, i32 1, i8 4, i8 0, i8 0, !16}
!16 = !{i32 3, i32 15}
!17 = !{i32 0, i64 16}
"#;

    const VERTEX_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @main() {
  ret void
}

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!2}
!dx.entryPoints = !{!3}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{!"vs", i32 6, i32 0}
!3 = !{void ()* @main, !"main", null, null, null}
"#;

    #[test]
    fn instruments_fragment_with_missing_position_and_sm67_flags() {
        let result = instrument(FRAGMENT_IR, Invocation::Fragment { x: 1, y: 2 }, 8, 1 << 7)
            .expect("instrumented");
        assert_eq!(result.uav_slot, 6);
        assert!(result.ir.contains("%tr.gm = and i1"));
        assert!(result.ir.contains("SV_Position"));
        assert!(result.ir.contains("i32 1, !\"SV_Position\""));
        assert!(result.ir.contains("i8 1, i8 0"));
        assert!(result.ir.contains("i64 8589934608"));
        assert!(!result.ir.contains("tr.reject:"));
        assert!(!result.ir.contains("%tr.body:"));
        assert!(
            result
                .ir
                .contains("br i1 %tr.gm, label %tr.trace.0, label %tr.skip.0")
        );
        assert_eq!(result.points.len(), 2);
        assert_eq!(
            result.points[1].instruction,
            "call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %2)"
        );
        assert_eq!(result.points[1].kind, ScalarKind::Float32);
        assert_eq!(result.points[1].components, 1);
        assert!(result.ir.contains("%tr.f1_0 = bitcast float %2 to i32"));
        assert!(result.ir.contains("%tr.a1_0 = add i32 %tr.base1, 8"));
    }

    #[test]
    fn instruments_constant_store_output_values() {
        let ir = FRAGMENT_IR.replace(
            "call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %2)",
            "call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %2)\n  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 3, float 1.000000e+00)",
        );
        let result =
            instrument(&ir, Invocation::Fragment { x: 1, y: 2 }, 8, 0).expect("instrumented");
        assert_eq!(result.points.len(), 3);
        assert_eq!(result.points[2].kind, ScalarKind::Float32);
        assert!(
            result.points[2]
                .instruction
                .ends_with("float 1.000000e+00)")
        );
        assert!(result.ir.contains("i32 1065353216"));
    }

    #[test]
    fn instruments_vertex_guard_and_allocates_input_rows() {
        let result = instrument(
            VERTEX_IR,
            Invocation::Vertex {
                vertex: 3,
                instance: 1,
            },
            8,
            0,
        )
        .expect("instrumented");
        assert_eq!(result.points.len(), 0);
        assert_eq!(result.uav_slot, 7);
        assert!(result.ir.contains("SV_VertexID"));
        assert!(result.ir.contains("SV_InstanceID"));
        assert!(result.ir.contains("i64 65552"));
        assert!(result.ir.contains("!dx.resources"));
        assert!(
            result
                .ir
                .contains("%tr.gvid = call i32 @dx.op.loadInput.i32")
        );
        assert!(result.ir.contains("%tr.gc0 = icmp eq i32 %tr.gvid, 3"));
        assert!(result.ir.contains("%tr.gc1 = icmp eq i32 %tr.giid, 1"));
    }

    #[test]
    fn splits_metadata_and_parses_types() {
        let tokens = split_top_level("i32 0, !{!5, !8}, !\"class<foo, bar>\"");
        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[1], "!{!5, !8}");
        assert_eq!(parse_type("<4 x float>").unwrap().0.render(), "<4 x float>");
        assert_eq!(parse_type("i32*").unwrap().0, IrType::Pointer);
        assert_eq!(parse_type("i64").unwrap().0, IrType::Int(64));
        assert_eq!(float_literal(0.5), "0x3FE0000000000000");
    }

    const LIBRARY_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.Payload = type { i32 }
%struct.RWByteAddressBuffer = type { i32 }
%"class.RWStructuredBuffer<unsigned int>" = type { i32 }

@"\01?Out@@3V?$RWStructuredBuffer@I@@A" = external constant %dx.types.Handle, align 4

define void @"\01?RayGen@@YAXXZ"() {
  %1 = load %dx.types.Handle, %dx.types.Handle* @"\01?Out@@3V?$RWStructuredBuffer@I@@A", align 4
  %2 = alloca %struct.Payload, align 8
  %3 = getelementptr inbounds %struct.Payload, %struct.Payload* %2, i32 0, i32 0
  store i32 0, i32* %3, align 8
  %4 = call i32 @dx.op.dispatchRaysIndex.i32(i32 145, i8 0)
  %5 = mul i32 %4, 3
  %6 = add i32 %5, 7
  store i32 %6, i32* %3, align 4
  ret void
}

define void @"\01?Miss@@YAXUPayload@@@Z"(%struct.Payload* %payload) {
  ret void
}

declare i32 @dx.op.dispatchRaysIndex.i32(i32, i8) #0

attributes #0 = { nounwind readnone }

!dx.version = !{!0}
!dx.shaderModel = !{!1}
!dx.resources = !{!2}
!dx.entryPoints = !{!5, !7, !9}
!0 = !{i32 1, i32 6}
!1 = !{!"lib", i32 6, i32 6}
!2 = !{!3}
!3 = !{null, !4, null, null}
!4 = !{!10}
!10 = !{i32 0, %"class.RWStructuredBuffer<unsigned int>"* bitcast (%dx.types.Handle* @"\01?Out@@3V?$RWStructuredBuffer@I@@A" to %"class.RWStructuredBuffer<unsigned int>"*), !"Out", i32 0, i32 0, i32 1, i32 12, i1 false, i1 false, i1 false, !11}
!11 = !{i32 1, i32 4}
!5 = !{null, !"", null, !2, null}
!6 = !{i32 0}
!7 = !{void (%struct.Payload*)* @"\01?Miss@@YAXUPayload@@@Z", !"\01?Miss@@YAXUPayload@@@Z", null, null, !8}
!8 = !{i32 8, i32 11, i32 6, i32 4, i32 5, !6}
!9 = !{void ()* @"\01?RayGen@@YAXXZ", !"\01?RayGen@@YAXXZ", null, null, !12}
!12 = !{i32 8, i32 7, i32 5, !6}
"#;

    #[test]
    fn lists_library_exports_with_demangled_names_and_stages() {
        let exports = library_exports(LIBRARY_IR).expect("exports");
        assert_eq!(
            exports,
            vec![
                LibraryExport {
                    name: "Miss".to_owned(),
                    stage: TraceStage::Miss,
                },
                LibraryExport {
                    name: "RayGen".to_owned(),
                    stage: TraceStage::RayGeneration,
                },
            ]
        );
    }

    #[test]
    fn instruments_sm66_library_export_with_global_handle_and_hoists_allocas() {
        let invocation = Invocation::Ray {
            stage: TraceStage::RayGeneration,
            x: 1,
            y: 0,
            z: 0,
        };
        let result = instrument_library(LIBRARY_IR, "RayGen", invocation, 8, 0)
            .expect("instrumented library");
        assert_eq!(result.uav_slot, 7);
        assert_eq!(result.points.len(), 3);
        assert!(
            result
                .ir
                .contains("@lampas.trace = external constant %dx.types.Handle, align 4")
        );
        assert!(result.ir.contains(
            "%tr.lib = call %dx.types.Handle @dx.op.createHandleForLib.dx.types.Handle(i32 160, %dx.types.Handle %tr.raw)"
        ));
        assert!(result.ir.contains(
            "%tr.h = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %tr.lib, %dx.types.ResourceProperties { i32 4107, i32 0 })"
        ));
        assert!(result.ir.contains("%tr.gc0 = icmp eq i32 %tr.gr0, 1"));
        assert!(result.ir.contains("%tr.gc1 = icmp eq i32 %tr.gr1, 0"));
        assert!(
            result
                .ir
                .contains("%struct.RWByteAddressBuffer* bitcast (%dx.types.Handle* @lampas.trace to %struct.RWByteAddressBuffer*)")
        );
        let alloc_index = result.ir.find("%1 = alloca %struct.Payload").unwrap();
        let guard_index = result.ir.find("%tr.gr0 =").unwrap();
        assert!(alloc_index < guard_index);
        assert!(result.ir.contains("%2 = load %dx.types.Handle"));
        assert_eq!(
            result.points[0].instruction,
            "%4 = call i32 @dx.op.dispatchRaysIndex.i32(i32 145, i8 0)"
        );
        assert_eq!(result.points[1].instruction, "%5 = mul i32 %4, 3");
        assert!(result.ir.contains("dx.op.bufferStore.i32"));
        assert!(result.ir.contains("dx.op.atomicBinOp.i32"));
        let global_index = result.ir.find("@lampas.trace =").unwrap();
        let define_index = result.ir.find("define void").unwrap();
        assert!(global_index < define_index);
    }

    #[test]
    fn instruments_sm63_library_with_typed_handle_and_skips_unused_trace_declarations() {
        let old_library =
            LIBRARY_IR.replace("!{!\"lib\", i32 6, i32 6}", "!{!\"lib\", i32 6, i32 3}");
        let invocation = Invocation::Ray {
            stage: TraceStage::RayGeneration,
            x: 0,
            y: 0,
            z: 0,
        };
        let result = instrument_library(&old_library, "RayGen", invocation, 8, 0)
            .expect("instrumented old library");
        assert!(
            result
                .ir
                .contains("@lampas.trace = external constant %struct.RWByteAddressBuffer, align 4")
        );
        assert!(result.ir.contains(
            "%tr.raw = load %struct.RWByteAddressBuffer, %struct.RWByteAddressBuffer* @lampas.trace, align 4"
        ));
        assert!(result.ir.contains(
            "%tr.h = call %dx.types.Handle @dx.op.createHandleForLib.struct.RWByteAddressBuffer(i32 160, %struct.RWByteAddressBuffer %tr.raw)"
        ));
        assert!(
            result
                .ir
                .contains("%struct.RWByteAddressBuffer* @lampas.trace, !\"\"")
        );
        let miss = instrument_library(
            &old_library,
            "Miss",
            Invocation::Ray {
                stage: TraceStage::Miss,
                x: 0,
                y: 0,
                z: 0,
            },
            8,
            0,
        )
        .expect("instrumented empty library export");
        assert!(miss.points.is_empty());
        assert!(!miss.ir.contains("dx.op.bufferStore"));
        assert!(!miss.ir.contains("dx.op.atomicBinOp"));
    }

    const NODE_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @node_main() {
  %1 = call i32 @dx.op.threadId.i32(i32 93, i32 0)
  %2 = add i32 %1, 3
  ret void
}

declare i32 @dx.op.threadId.i32(i32, i32) #0

attributes #0 = { nounwind readnone }

!dx.version = !{!0}
!dx.shaderModel = !{!1}
!dx.entryPoints = !{!2, !3}
!0 = !{i32 1, i32 8}
!1 = !{!"lib", i32 6, i32 8}
!2 = !{null, !"", null, null, null}
!3 = !{void ()* @node_main, !"node_main", null, null, !4}
!4 = !{i32 8, i32 15, i32 4, !5}
!5 = !{i32 1, i32 1, i32 1}
"#;

    #[test]
    fn instruments_work_graph_node_export_as_compute_without_resources() {
        let exports = library_exports(NODE_IR).expect("node exports");
        assert_eq!(
            exports,
            vec![LibraryExport {
                name: "node_main".to_owned(),
                stage: TraceStage::Compute,
            }]
        );
        let result = instrument_library(
            NODE_IR,
            "node_main",
            Invocation::Compute { x: 1, y: 0, z: 0 },
            8,
            0,
        )
        .expect("instrumented node shader");
        assert!(result.ir.contains("!dx.resources = !{!"));
        assert!(
            result
                .ir
                .contains("@lampas.trace = external constant %dx.types.Handle")
        );
        assert!(result.ir.contains("%tr.gc0 = icmp eq i32 %tr.gtx, 1"));
        assert_eq!(result.ir.matches("i64 8589934608").count(), 2);
        assert_eq!(result.points.len(), 2);
        assert_eq!(result.points[1].instruction, "%2 = add i32 %1, 3");
    }

    #[test]
    fn rejects_missing_or_mismatched_library_exports() {
        let invocation = Invocation::Ray {
            stage: TraceStage::Callable,
            x: 0,
            y: 0,
            z: 0,
        };
        let error = instrument_library(LIBRARY_IR, "RayGen", invocation, 8, 0).unwrap_err();
        assert!(matches!(error, Error::DxilUnsupported(_)));
        let error = instrument_library(LIBRARY_IR, "Missing", invocation, 8, 0).unwrap_err();
        assert!(matches!(error, Error::DxilUnsupported(_)));
        assert_eq!(entry_export_name("\\01?RayGen@@YAXXZ"), "RayGen");
        assert_eq!(entry_export_name("\u{1}?Miss@@YAXUPayload@@@Z"), "Miss");
        assert_eq!(entry_export_name("main"), "main");
    }

    const WORKGROUP_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.RWByteAddressBuffer = type { i32 }

@"\01?shared_data@@3PAIA" = internal addrspace(3) global [64 x i32] undef, align 4

define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 0, i32 0, i1 false)
  %2 = call i32 @dx.op.threadId.i32(i32 93, i32 0)
  %3 = add i32 %2, 1
  %4 = getelementptr [64 x i32], [64 x i32] addrspace(3)* @"\01?shared_data@@3PAIA", i32 0, i32 %2
  store i32 %3, i32 addrspace(3)* %4, align 4
  call void @dx.op.barrier(i32 80, i32 9)
  %5 = load i32, i32 addrspace(3)* %4, align 4
  %6 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 %5, i8 0, i8 1)
  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %1, i32 0, i32 undef, i32 %6, i32 undef, i32 undef, i32 undef, i8 1)
  ret void
}

declare i32 @dx.op.threadId.i32(i32, i32) #0
declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #1
declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8) #2
declare void @dx.op.barrier(i32, i32) #3
declare i32 @dx.op.waveActiveOp.i32(i32, i32, i8, i8) #0

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind readonly }
attributes #2 = { nounwind }
attributes #3 = { noduplicate nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!2}
!dx.resources = !{!3}
!dx.entryPoints = !{!7}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{!"cs", i32 6, i32 0}
!3 = !{null, !4, null, null}
!4 = !{!5}
!5 = !{i32 0, %struct.RWByteAddressBuffer* undef, !"", i32 0, i32 0, i32 1, i32 11, i1 false, i1 false, i1 false, null}
!6 = !{i32 0, i64 16, i32 4}
!7 = !{void ()* @main, !"main", null, !3, !6}
"#;

    #[test]
    fn workgroup_scope_instruments_group_guard_barriers_and_shared_stores() {
        let result = instrument_scope(
            WORKGROUP_IR,
            TraceScope::Workgroup {
                workgroup: [2, 0, 1],
            },
            8,
            0,
        )
        .expect("instrumented workgroup shader");
        let memories: Vec<TraceMemory> = result.points.iter().map(|point| point.memory).collect();
        assert_eq!(
            memories,
            vec![
                TraceMemory::Register,
                TraceMemory::Register,
                TraceMemory::Workgroup,
                TraceMemory::Workgroup,
                TraceMemory::Register,
            ]
        );
        assert_eq!(result.points[2].access, TraceAccess::Write);
        assert_eq!(result.points[3].access, TraceAccess::Read);
        assert!(result.points[2].instruction.starts_with("store i32"));
        assert!(result.points[3].instruction.contains("= load i32"));
        let subgroup = result.points[4].subgroup.expect("subgroup operation");
        assert_eq!(subgroup.op, SubgroupOp::Add);
        assert_eq!(subgroup.source, Some(3));
        assert!(
            result
                .ir
                .contains("%tr.gg0 = call i32 @dx.op.groupId.i32(i32 94, i32 0)")
        );
        assert!(result.ir.contains("icmp eq i32 %tr.gg0, 2"));
        assert!(
            result
                .ir
                .contains("%tr.gg2 = call i32 @dx.op.groupId.i32(i32 94, i32 2)")
        );
        assert!(result.ir.contains("icmp eq i32 %tr.gg2, 1"));
        assert!(
            result
                .ir
                .contains("%tr.ginv = call i32 @dx.op.flattenedThreadIdInGroup.i32(i32 96)")
        );
        assert!(result.ir.contains("add i32 %tr.ginv, 1"));
        assert!(
            result
                .ir
                .contains(&format!("i32 {}", (crate::trace::BARRIER_TAG as i32)))
        );
        assert!(
            result
                .ir
                .contains("i32 78, %dx.types.Handle %tr.h, i32 0, i32 576")
        );
    }

    #[test]
    fn workgroup_scope_instruments_dxil_library_compute_export() {
        let library = WORKGROUP_IR
            .replace("!\"cs\", i32 6, i32 0", "!\"lib\", i32 6, i32 6")
            .replace(
                "!dx.entryPoints = !{!7}",
                "!dx.entryPoints = !{!8, !9}\n\
                 !8 = !{null, !\"\", null, !3, null}\n\
                 !9 = !{void ()* @main, !\"main\", null, !3, !10}\n\
                 !10 = !{i32 8, i32 5}",
            );
        let result = instrument_library_scope(
            &library,
            "main",
            TraceScope::Workgroup {
                workgroup: [1, 2, 3],
            },
            8,
            0,
        )
        .expect("instrumented library workgroup trace");
        assert!(
            result
                .points
                .iter()
                .any(|point| point.memory == TraceMemory::Workgroup
                    && point.access == TraceAccess::Write)
        );
        assert!(result.points.iter().any(
            |point| point.memory == TraceMemory::Workgroup && point.access == TraceAccess::Read
        ));
        assert!(
            result
                .ir
                .contains("%tr.gg0 = call i32 @dx.op.groupId.i32(i32 94, i32 0)")
        );
        assert!(result.ir.contains("icmp eq i32 %tr.gg0, 1"));
        assert!(
            result
                .ir
                .contains("%tr.gg2 = call i32 @dx.op.groupId.i32(i32 94, i32 2)")
        );
        assert!(result.ir.contains("icmp eq i32 %tr.gg2, 3"));
        assert!(result.ir.contains("flattenedThreadIdInGroup"));
        assert!(result.ir.contains("@lampas.trace"));
        assert!(
            result
                .ir
                .contains(&format!("i32 {}", crate::trace::BARRIER_TAG as i32))
        );
    }

    #[test]
    fn workgroup_scope_rejects_non_compute_shaders() {
        let error = instrument_scope(
            FRAGMENT_IR,
            TraceScope::Workgroup {
                workgroup: [0, 0, 0],
            },
            8,
            0,
        )
        .unwrap_err();
        assert!(error.to_string().contains("not compute"), "{error}");
    }
}
