use std::collections::HashMap;

use crate::counts::Plan;
use crate::error::{Error, Result};
use crate::trace::{
    BARRIER_TAG, BarrierKind, BarrierSignature, Invocation, MAX_CAPACITY, PAYLOAD_WORD,
    RECORD_WORDS, ScalarKind, SubgroupOp, SubgroupOperation, TraceAccess, TraceMemory, TracePoint,
    TraceRole, TraceScope, TraceStage,
};

use super::build::{BodyEditor, Code};
use super::interface::{self, Access, EntryPoint};
use super::ir::*;

const MAX_BUFFER_INDEX: u32 = 30;
const ATOMIC_ADD: &str = "air.atomic.global.add.u.i32";
const NEW_RESULT: u32 = 0x8000_0000;

fn metal(message: impl Into<String>) -> Error {
    Error::MetallibUnsupported(message.into())
}

struct Types {
    i1: u32,
    i32: u32,
    i64: u32,
    float: u32,
    ptr1: u32,
    ptr0: u32,
}

fn prepare_types(module: &mut Module) -> Types {
    let i1 = module.ensure_type(Type::Integer(1));
    let i32 = module.ensure_type(Type::Integer(32));
    let i64 = module.ensure_type(Type::Integer(64));
    let float = module.ensure_type(Type::Float);
    let ptr1 = module.ensure_type(Type::TypedPointer {
        pointee: i32,
        address_space: 1,
    });
    let ptr0 = module.ensure_type(Type::TypedPointer {
        pointee: i32,
        address_space: 0,
    });
    Types {
        i1,
        i32,
        i64,
        float,
        ptr1,
        ptr0,
    }
}

fn ensure_i32_constants(module: &mut Module, values: &[i64]) -> Result<()> {
    let ty = module.ensure_type(Type::Integer(32));
    let mut missing = Vec::new();
    for value in values {
        let constant = Constant::Integer {
            value: *value,
            width: 32,
        };
        if !module
            .constants
            .iter()
            .any(|entry| entry.ty == ty && entry.constant == constant)
            && !missing
                .iter()
                .any(|entry: &ConstantEntry| entry.ty == ty && entry.constant == constant)
        {
            missing.push(ConstantEntry { ty, constant });
        }
    }
    if !missing.is_empty() {
        module.append_constants(missing)?;
    }
    Ok(())
}

fn ensure_constant(module: &mut Module, ty: u32, constant: Constant) -> Result<()> {
    module.add_module_constant(ty, constant)?;
    Ok(())
}

fn constant_id(module: &Module, ty: u32, constant: &Constant) -> Result<u32> {
    module
        .constants
        .iter()
        .position(|entry| entry.ty == ty && &entry.constant == constant)
        .map(|index| (module.globals.len() + index) as u32)
        .ok_or_else(|| metal("instrumentation constant is missing"))
}

fn i32_id(module: &Module, value: i64) -> Result<u32> {
    let ty = module
        .type_index(&Type::Integer(32))
        .ok_or_else(|| metal("i32 type is missing"))?;
    constant_id(module, ty, &Constant::Integer { value, width: 32 })
}

fn i64_id(module: &Module, value: i64) -> Result<u32> {
    let ty = module
        .type_index(&Type::Integer(64))
        .ok_or_else(|| metal("i64 type is missing"))?;
    constant_id(module, ty, &Constant::Integer { value, width: 64 })
}

fn float_id(module: &Module, value: f32) -> Result<u32> {
    let ty = module
        .type_index(&Type::Float)
        .ok_or_else(|| metal("float type is missing"))?;
    constant_id(
        module,
        ty,
        &Constant::Float {
            bits: u64::from(value.to_bits()),
            width: 32,
        },
    )
}

fn choose_buffer_index(entry: &EntryPoint, reserved: &[u32]) -> Result<u32> {
    let mut used = std::collections::BTreeSet::new();
    for argument in &entry.arguments {
        if matches!(
            argument.kind.as_str(),
            "air.buffer" | "air.constant" | "air.indirect_buffer" | "air.indirect_constant"
        ) && let Some(index) = argument.location_index
        {
            used.insert(index);
        }
    }
    used.extend(reserved.iter().copied());
    (0..=MAX_BUFFER_INDEX)
        .find(|index| !used.contains(index))
        .ok_or_else(|| metal("Metal shader has no free buffer binding index for instrumentation"))
}

fn i32_value(value: u32) -> i64 {
    i64::from(value as i32)
}

fn metadata_int(module: &mut Module, value: i64) -> Result<MdRef> {
    let constant = i32_id(module, value)?;
    Ok(module.i32_metadata(constant))
}

fn append_argument_metadata(
    module: &mut Module,
    function: &str,
    param_index: u32,
    kind: &str,
    location: Option<u32>,
    access: Access,
    address_space: Option<u32>,
    type_name: &str,
    arg_name: &str,
) -> Result<()> {
    let index_ref = metadata_int(module, i32_value(param_index))?;
    let kind_ref = module.metadata_string(kind);
    let mut operands = vec![index_ref, kind_ref];
    if let Some(location) = location {
        let location_key = module.metadata_string("air.location_index");
        let location_ref = metadata_int(module, i32_value(location))?;
        let count_ref = metadata_int(module, 1)?;
        operands.extend([location_key, location_ref, count_ref]);
    }
    let access_name = match access {
        Access::Read => "air.read",
        Access::Write => "air.write",
        Access::ReadWrite => "air.read_write",
        Access::Sample => "air.sample",
        Access::None => "air.read_write",
    };
    operands.push(module.metadata_string(access_name));
    if let Some(address_space) = address_space {
        let key = module.metadata_string("air.address_space");
        let value = metadata_int(module, i32_value(address_space))?;
        operands.extend([key, value]);
    }
    if location.is_some() {
        let size_key = module.metadata_string("air.arg_type_size");
        let size = metadata_int(module, 4)?;
        let align_key = module.metadata_string("air.arg_type_align_size");
        let align = metadata_int(module, 4)?;
        operands.extend([size_key, size, align_key, align]);
    }
    let type_key = module.metadata_string("air.arg_type_name");
    let type_value = module.metadata_string(type_name);
    let name_key = module.metadata_string("air.arg_name");
    let name_value = module.metadata_string(arg_name);
    operands.extend([type_key, type_value, name_key, name_value]);
    let node = module.metadata.node(operands);
    let arguments = module.entry_argument_node(function).ok_or_else(|| {
        metal(format!(
            "Metal entry metadata for function {function} is missing"
        ))
    })?;
    match module.metadata.items.get_mut(arguments) {
        Some(MetadataItem::Node { operands, .. }) => {
            operands.push(MdRef::Item(node));
        }
        _ => return Err(metal("Metal entry argument metadata node is missing")),
    }
    Ok(())
}

fn validate_stage(stage: TraceStage, label: &str) -> Result<()> {
    if matches!(
        stage,
        TraceStage::Vertex
            | TraceStage::Fragment
            | TraceStage::Compute
            | TraceStage::Object
            | TraceStage::Mesh
            | TraceStage::Tile
    ) {
        Ok(())
    } else {
        Err(metal(format!(
            "Metal shader {label} does not support {} shaders",
            stage.name()
        )))
    }
}

fn expect_scope(stage: TraceStage, scope: TraceScope) -> Result<()> {
    let valid = match scope {
        TraceScope::Invocation(invocation) => matches!(
            (stage, invocation),
            (TraceStage::Vertex, Invocation::Vertex { .. })
                | (TraceStage::Fragment, Invocation::Fragment { .. })
                | (TraceStage::Compute, Invocation::Compute { .. })
                | (TraceStage::Object, Invocation::Object { .. })
                | (TraceStage::Mesh, Invocation::Mesh { .. })
                | (TraceStage::Tile, Invocation::Tile { .. })
        ),
        TraceScope::Workgroup { .. } => stage == TraceStage::Compute,
    };
    if valid {
        Ok(())
    } else {
        Err(Error::MslUnsupported(
            "shader trace scope does not match its shader stage".to_owned(),
        ))
    }
}

#[derive(Clone, Copy)]
enum TraceAction {
    Result(usize),
    Operand {
        point: usize,
        value: u32,
        element_ty: u32,
    },
    Store(usize),
    Barrier(BarrierKind, BarrierSignature),
}

struct AirSubgroupRef {
    point: usize,
    call: usize,
    name: String,
    source: Option<u32>,
    lane: Option<u32>,
    broadcast_first: bool,
}

fn synthetic_operand_point(
    module: &Module,
    snapshot: &FunctionBody,
    call: usize,
    value: u32,
    label: String,
    points: &mut Vec<TracePoint>,
    actions: &mut Vec<(usize, TraceAction)>,
    synthetic: &mut HashMap<u32, u32>,
) -> Option<u32> {
    if let Some(&point) = synthetic.get(&value) {
        return Some(point);
    }
    let ty = module.value_type(Some(snapshot), value)?;
    let (kind, components, element_ty) = traceable_type(module, ty)?;
    if components != 1 {
        return None;
    }
    let point = points.len() as u32;
    points.push(TracePoint {
        result_id: point,
        instruction: label,
        kind,
        components,
        memory: TraceMemory::Register,
        access: TraceAccess::Value,
        role: TraceRole::Value,
        subgroup: None,
        source: snapshot.instruction_sources.get(call).cloned().flatten(),
    });
    actions.push((
        call,
        TraceAction::Operand {
            point: point as usize,
            value,
            element_ty,
        },
    ));
    synthetic.insert(value, point);
    Some(point)
}

fn constant_integer(module: &Module, body: &FunctionBody, id: u32) -> Option<i64> {
    if let Some(ValueKind::Constant(Constant::Integer { value, .. })) =
        module.value_kinds.get(id as usize)
    {
        return Some(*value);
    }
    if id >= body.first_local
        && let Some(ValueKind::Constant(Constant::Integer { value, .. })) =
            body.local_kinds.get((id - body.first_local) as usize)
    {
        return Some(*value);
    }
    None
}

fn pointer_address_space(module: &Module, body: &FunctionBody, id: u32) -> Option<u32> {
    let ty = module.value_type(Some(body), id)?;
    match module.types.get(ty as usize)? {
        Type::Pointer { address_space } => Some(*address_space),
        Type::TypedPointer { address_space, .. } => Some(*address_space),
        _ => None,
    }
}

fn air_barrier_signature(
    module: &Module,
    body: &FunctionBody,
    name: &str,
    args: &[u32],
) -> Option<(BarrierKind, BarrierSignature)> {
    if name.starts_with("air.mem.barrier") {
        let memory_scope = if name.ends_with("device") {
            Some(2)
        } else if name.ends_with("threadgroup") {
            Some(1)
        } else {
            None
        };
        return Some((
            BarrierKind::Memory,
            BarrierSignature {
                execution_scope: None,
                memory_scope,
                semantics: 0,
            },
        ));
    }
    if !name.contains("barrier")
        || !(name.contains("wg") || name.contains("simdgroup") || name.contains("threadgroup"))
    {
        return None;
    }
    let simdgroup = name.contains("simdgroup");
    let execution = if simdgroup { 4 } else { 1 };
    let constant = |index: usize| -> Option<u32> {
        args.get(index)
            .and_then(|arg| constant_integer(module, body, *arg))
            .and_then(|value| u32::try_from(value).ok())
    };
    let flags = constant(0).unwrap_or(0);
    let (order, scope) = if args.len() >= 3 {
        (constant(1).unwrap_or(5), constant(2).unwrap_or(execution))
    } else if args.len() == 2 {
        (5, constant(1).unwrap_or(execution))
    } else {
        (5, execution)
    };
    Some((
        BarrierKind::Control,
        BarrierSignature {
            execution_scope: Some(execution),
            memory_scope: Some(scope),
            semantics: flags | (order << 8),
        },
    ))
}

fn air_subgroup_op(name: &str) -> Option<SubgroupOp> {
    if !name.contains("simdgroup") && !name.starts_with("air.simd") {
        return None;
    }
    Some(if name.contains("ballot") {
        SubgroupOp::Ballot
    } else if name.contains("broadcast") {
        SubgroupOp::Broadcast
    } else if name.contains("shuffle") {
        SubgroupOp::Shuffle
    } else if name.ends_with("_all") || name.contains("_all.") {
        SubgroupOp::All
    } else if name.ends_with("_any") || name.contains("_any.") {
        SubgroupOp::Any
    } else if name.contains("sum") || name.contains("add") {
        SubgroupOp::Add
    } else if name.contains("prod") || name.contains("mul") {
        SubgroupOp::Mul
    } else if name.contains("min") {
        SubgroupOp::Min
    } else if name.contains("max") {
        SubgroupOp::Max
    } else if name.contains("and") {
        SubgroupOp::BitAnd
    } else if name.contains("xor") {
        SubgroupOp::BitXor
    } else if name.contains("or") {
        SubgroupOp::BitOr
    } else {
        SubgroupOp::Other
    })
}

fn traceable_scalar_kind(module: &Module, ty: u32) -> Option<ScalarKind> {
    Some(match module.types.get(ty as usize)? {
        Type::Integer(1) => ScalarKind::Bool,
        Type::Integer(16) => ScalarKind::Int16,
        Type::Integer(32) => ScalarKind::Int32,
        Type::Integer(64) => ScalarKind::Int64,
        Type::Half => ScalarKind::Float16,
        Type::BFloat => ScalarKind::BFloat16,
        Type::Float => ScalarKind::Float32,
        Type::Double => ScalarKind::Float64,
        Type::Target { name, .. } => {
            let scalar = super::emit::target_scalar(name)?;
            match scalar.kind {
                crate::interface::ScalarKind::BFloat16 => ScalarKind::BFloat16,
                crate::interface::ScalarKind::Float8E4M3 => ScalarKind::Float8E4M3,
                crate::interface::ScalarKind::Float8E5M2 => ScalarKind::Float8E5M2,
                crate::interface::ScalarKind::Float6E2M3 => ScalarKind::Float6E2M3,
                crate::interface::ScalarKind::Float6E3M2 => ScalarKind::Float6E3M2,
                crate::interface::ScalarKind::Float4E2M1 => ScalarKind::Float4E2M1,
                crate::interface::ScalarKind::Float8E8M0 => ScalarKind::Float8E8M0,
                crate::interface::ScalarKind::MxInt8 => ScalarKind::MxInt8,
                _ => return None,
            }
        }
        _ => return None,
    })
}

fn traceable_type(module: &Module, ty: u32) -> Option<(ScalarKind, u32, u32)> {
    if let Some(kind) = traceable_scalar_kind(module, ty) {
        return Some((kind, 1, ty));
    }
    match module.types.get(ty as usize)? {
        Type::Vector {
            count,
            element,
            scalable: false,
        } if (2..=4).contains(count) => {
            let kind = traceable_scalar_kind(module, *element)?;
            Some((kind, *count as u32, *element))
        }
        _ => None,
    }
}

fn resolve_inserted(results: &[u32], marker: u32) -> Result<u32> {
    let ordinal = (marker & !NEW_RESULT) as usize;
    results
        .get(ordinal)
        .copied()
        .ok_or_else(|| metal("instrumentation value marker is out of range"))
}

fn declare_atomic_add(module: &mut Module, types: &Types) -> Result<(u32, u32)> {
    let function_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: types.i32,
        params: vec![types.ptr1, types.i32, types.i32, types.i32, types.i1],
    });
    let global = GlobalValue {
        kind: GlobalKind::Function,
        name: ATOMIC_ADD.to_owned(),
        type_id: function_ty,
        constant: false,
        initializer: None,
        linkage: 0,
        visibility: 0,
        unnamed_addr: 0,
        thread_local: 0,
        alignment: 0,
        section: None,
        dll_storage: 0,
        comdat: None,
        attributes: 0,
        dso_local: 0,
        is_proto: true,
        calling_convention: 0,
        aliasee: 0,
        address_space: 0,
        metadata: Vec::new(),
    };
    let callee = module.append_global(global)?;
    Ok((callee, function_ty))
}

pub struct TraceInstrumented {
    pub bitcode: Vec<u8>,
    pub points: Vec<TracePoint>,
    pub buffer_index: u32,
    pub capacity: u32,
    pub buffer_bytes: u64,
    pub counter_offset: Option<u64>,
}

struct PointWriter<'a> {
    module: &'a Module,
    i32_ty: u32,
    i64_ty: u32,
    f32_ty: u32,
    ptr1: u32,
    buffer_arg: u32,
    base: u32,
    cond: u32,
    scratch: u32,
    shift32: u32,
    kind: ScalarKind,
    value_ty: u32,
}

impl<'a> PointWriter<'a> {
    fn write_word(&self, code: &mut Code, word: u32, value: u32) -> Result<()> {
        let word_id = i32_id(self.module, i64::from(word))?;
        let offset = code.binop(BinopKind::Add, self.i32_ty, self.base, word_id);
        let index = code.select(self.cond, offset, self.scratch, self.i32_ty);
        let sentinel = i32_id(self.module, i32_value(u32::MAX))?;
        let stored = code.select(self.cond, value, sentinel, self.i32_ty);
        let pointer = code.gep(self.i32_ty, self.ptr1, self.buffer_arg, &[index]);
        code.store(stored, pointer);
        Ok(())
    }

    fn component(&self, code: &mut Code, word: &mut u32, value: u32) -> Result<()> {
        match self.kind {
            ScalarKind::Bool => {
                let extended = code.cast(1, self.i32_ty, value);
                self.write_word(code, *word, extended)?;
                *word += 1;
            }
            ScalarKind::Int32 | ScalarKind::Uint32 => {
                self.write_word(code, *word, value)?;
                *word += 1;
            }
            ScalarKind::Int16 => {
                let extended = code.cast(2, self.i32_ty, value);
                self.write_word(code, *word, extended)?;
                *word += 1;
            }
            ScalarKind::Uint16 => {
                let extended = code.cast(1, self.i32_ty, value);
                self.write_word(code, *word, extended)?;
                *word += 1;
            }
            ScalarKind::Float32 => {
                let bits = code.cast(11, self.i32_ty, value);
                self.write_word(code, *word, bits)?;
                *word += 1;
            }
            ScalarKind::Float8E4M3
            | ScalarKind::Float8E5M2
            | ScalarKind::Float6E2M3
            | ScalarKind::Float6E3M2
            | ScalarKind::Float4E2M1
            | ScalarKind::Float8E8M0
            | ScalarKind::MxInt8 => {
                if matches!(
                    self.module.types.get(self.value_ty as usize),
                    Some(Type::Integer(_))
                ) {
                    let bits = code.cast(1, self.i32_ty, value);
                    self.write_word(code, *word, bits)?;
                } else {
                    let float = code.cast(8, self.f32_ty, value);
                    let bits = code.cast(11, self.i32_ty, float);
                    self.write_word(code, *word, bits)?;
                }
                *word += 1;
            }
            ScalarKind::Float16 | ScalarKind::BFloat16 => {
                let float = code.cast(8, self.f32_ty, value);
                let bits = code.cast(11, self.i32_ty, float);
                self.write_word(code, *word, bits)?;
                *word += 1;
            }
            ScalarKind::Int64 | ScalarKind::Uint64 => {
                let low = code.cast(0, self.i32_ty, value);
                let shift = code.binop(BinopKind::Lshr, self.i64_ty, value, self.shift32);
                let high = code.cast(0, self.i32_ty, shift);
                self.write_word(code, *word, low)?;
                self.write_word(code, *word + 1, high)?;
                *word += 2;
            }
            ScalarKind::Float64 => {
                let bits = code.cast(11, self.i64_ty, value);
                let low = code.cast(0, self.i32_ty, bits);
                let shift = code.binop(BinopKind::Lshr, self.i64_ty, bits, self.shift32);
                let high = code.cast(0, self.i32_ty, shift);
                self.write_word(code, *word, low)?;
                self.write_word(code, *word + 1, high)?;
                *word += 2;
            }
        }
        Ok(())
    }
}

pub fn instrument_trace(
    bitcode: &[u8],
    function: &str,
    stage: TraceStage,
    scope: TraceScope,
    capacity: u32,
    reserved_buffers: &[u32],
) -> Result<TraceInstrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::TraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    validate_stage(stage, "trace")?;
    expect_scope(stage, scope)?;
    let workgroup_scope = scope.workgroup();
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
    let buffer_index = choose_buffer_index(&entry, reserved_buffers)?;
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| {
            metal(format!(
                "Metal function {function} has no AIR function body"
            ))
        })?
        .clone();
    let lines = super::instruction_lines(&module, &snapshot);
    let mut builtins: Vec<(&str, &str)> = match stage {
        TraceStage::Vertex => vec![("air.vertex_id", "uint"), ("air.instance_id", "uint")],
        TraceStage::Fragment => vec![("air.position", "float4")],
        TraceStage::Compute | TraceStage::Object | TraceStage::Mesh => {
            vec![("air.thread_position_in_grid", "uint3")]
        }
        TraceStage::Tile => vec![("air.pixel_position_in_tile", "uint2")],
        _ => Vec::new(),
    };
    if workgroup_scope.is_some() {
        builtins.extend([
            ("air.threadgroup_position_in_grid", "uint3"),
            ("air.thread_index_in_threadgroup", "uint"),
            ("air.thread_index_in_simdgroup", "uint"),
        ]);
    }
    let old_param_count = match module
        .types
        .get(module.globals[global_index].type_id as usize)
    {
        Some(Type::Function { params, .. }) => params.len() as u32,
        _ => return Err(metal("function type is missing")),
    };
    let mut new_param_types: Vec<u32> = Vec::new();
    let mut builtin_param_indexes: Vec<u32> = Vec::new();
    let mut builtin_is_new: Vec<bool> = Vec::new();
    for (kind, _) in &builtins {
        if let Some(argument) = entry.arguments.iter().find(|arg| arg.kind == *kind) {
            builtin_param_indexes.push(argument.param_index);
            builtin_is_new.push(false);
            continue;
        }
        let element_ty = if *kind == "air.position" {
            module.ensure_type(Type::Float)
        } else {
            module.ensure_type(Type::Integer(32))
        };
        let param_ty = match *kind {
            "air.vertex_id" | "air.instance_id" => element_ty,
            "air.position" => module.ensure_type(Type::Vector {
                count: 4,
                element: element_ty,
                scalable: false,
            }),
            "air.thread_position_in_grid" | "air.threadgroup_position_in_grid" => module
                .ensure_type(Type::Vector {
                    count: 3,
                    element: element_ty,
                    scalable: false,
                }),
            "air.pixel_position_in_tile" => module.ensure_type(Type::Vector {
                count: 2,
                element: element_ty,
                scalable: false,
            }),
            _ => element_ty,
        };
        let param_index = old_param_count + 1 + new_param_types.len() as u32;
        new_param_types.push(param_ty);
        builtin_param_indexes.push(param_index);
        builtin_is_new.push(true);
    }
    let types = prepare_types(&mut module);

    let mut point_specs: Vec<(usize, TracePoint)> = Vec::new();
    let mut subgroup_refs: Vec<AirSubgroupRef> = Vec::new();
    let mut value_points: HashMap<u32, u32> = HashMap::new();
    for (index, instruction_value) in snapshot.instruction_values.iter().enumerate() {
        let Some(value) = instruction_value else {
            continue;
        };
        let Some(result_ty) = snapshot
            .local_types
            .get((*value - snapshot.first_local) as usize)
            .copied()
        else {
            continue;
        };
        let Some((kind, components, _)) = traceable_type(&module, result_ty) else {
            continue;
        };
        let instruction = snapshot.instructions.get(index);
        let mut pending_subgroup = None;
        let (memory, access, subgroup) = match instruction {
            Some(Instruction::Load {
                pointer, ordering, ..
            }) if workgroup_scope.is_some()
                && pointer_address_space(&module, &snapshot, *pointer) == Some(3) =>
            {
                (
                    TraceMemory::Workgroup,
                    if *ordering == 0 {
                        TraceAccess::Read
                    } else {
                        TraceAccess::Atomic
                    },
                    None,
                )
            }
            Some(Instruction::AtomicRmw { pointer, .. })
            | Some(Instruction::CmpXchg { pointer, .. })
                if workgroup_scope.is_some()
                    && pointer_address_space(&module, &snapshot, *pointer) == Some(3) =>
            {
                (TraceMemory::Workgroup, TraceAccess::Atomic, None)
            }
            Some(Instruction::Call { callee, args, .. }) if workgroup_scope.is_some() => {
                let name = super::emit::callee_name(&module, *callee).unwrap_or_default();
                if name.starts_with("air.atomic.") {
                    let memory = if name.contains(".local.") {
                        TraceMemory::Workgroup
                    } else {
                        TraceMemory::Register
                    };
                    (memory, TraceAccess::Atomic, None)
                } else {
                    let subgroup = (components == 1).then(|| {
                        air_subgroup_op(name).map(|op| {
                            let broadcast_first = name.contains("broadcast_first");
                            let lane = if matches!(op, SubgroupOp::Broadcast | SubgroupOp::Shuffle)
                                && !broadcast_first
                            {
                                args.get(1).copied()
                            } else {
                                None
                            };
                            pending_subgroup = Some((
                                name.to_owned(),
                                args.first().copied(),
                                lane,
                                broadcast_first,
                            ));
                            SubgroupOperation {
                                op,
                                source: None,
                                lane: broadcast_first.then_some(0),
                                lane_source: None,
                            }
                        })
                    });
                    (
                        TraceMemory::Register,
                        TraceAccess::Value,
                        subgroup.flatten(),
                    )
                }
            }
            _ => (TraceMemory::Register, TraceAccess::Value, None),
        };
        let result_id = point_specs.len() as u32;
        if let Some((name, source, lane, broadcast_first)) = pending_subgroup {
            subgroup_refs.push(AirSubgroupRef {
                point: result_id as usize,
                call: index,
                name,
                source,
                lane,
                broadcast_first,
            });
        }
        if let Some(value) = instruction_value {
            value_points.insert(*value, result_id);
        }
        point_specs.push((
            index,
            TracePoint {
                result_id,
                instruction: lines.get(index).cloned().unwrap_or_default(),
                kind,
                components,
                memory,
                access,
                role: TraceRole::Value,
                subgroup,
                source: snapshot.instruction_sources.get(index).cloned().flatten(),
            },
        ));
    }
    let mut points: Vec<TracePoint> = point_specs.iter().map(|(_, point)| point.clone()).collect();
    let mut actions: Vec<(usize, TraceAction)> = point_specs
        .iter()
        .map(|(index, point)| (*index, TraceAction::Result(point.result_id as usize)))
        .collect();
    let mut synthetic_values: HashMap<u32, u32> = HashMap::new();
    for reference in subgroup_refs {
        let mut source = reference
            .source
            .and_then(|arg| value_points.get(&arg).copied());
        if source.is_none()
            && let Some(arg) = reference.source
        {
            source = synthetic_operand_point(
                &module,
                &snapshot,
                reference.call,
                arg,
                format!("{} source", reference.name),
                &mut points,
                &mut actions,
                &mut synthetic_values,
            );
        }
        let mut lane = reference.broadcast_first.then_some(0);
        let mut lane_source = None;
        if !reference.broadcast_first
            && let Some(arg) = reference.lane
        {
            if let Some(value) = constant_integer(&module, &snapshot, arg)
                && let Ok(value) = u32::try_from(value)
            {
                lane = Some(value);
            } else if let Some(pointer) = value_points.get(&arg).copied() {
                lane_source = Some(pointer);
            } else {
                lane_source = synthetic_operand_point(
                    &module,
                    &snapshot,
                    reference.call,
                    arg,
                    format!("{} lane", reference.name),
                    &mut points,
                    &mut actions,
                    &mut synthetic_values,
                );
            }
        }
        if let Some(operation) = points[reference.point].subgroup.as_mut() {
            operation.source = source;
            operation.lane = lane;
            operation.lane_source = lane_source;
        }
    }
    if workgroup_scope.is_some() {
        for (index, instruction) in snapshot.instructions.iter().enumerate() {
            match instruction {
                Instruction::Store {
                    value,
                    pointer,
                    ordering,
                    ..
                } if pointer_address_space(&module, &snapshot, *pointer) == Some(3) => {
                    let Some(value_ty) = module.value_type(Some(&snapshot), *value) else {
                        continue;
                    };
                    let Some((kind, components, _)) = traceable_type(&module, value_ty) else {
                        continue;
                    };
                    if components * kind.words() > RECORD_WORDS - PAYLOAD_WORD {
                        continue;
                    }
                    let point = points.len();
                    points.push(TracePoint {
                        result_id: point as u32,
                        instruction: lines.get(index).cloned().unwrap_or_default(),
                        kind,
                        components,
                        memory: TraceMemory::Workgroup,
                        access: if *ordering == 0 {
                            TraceAccess::Write
                        } else {
                            TraceAccess::Atomic
                        },
                        role: TraceRole::Value,
                        subgroup: None,
                        source: snapshot.instruction_sources.get(index).cloned().flatten(),
                    });
                    actions.push((index, TraceAction::Store(point)));
                }
                Instruction::Fence { ordering, .. } => {
                    actions.push((
                        index,
                        TraceAction::Barrier(
                            BarrierKind::Memory,
                            BarrierSignature {
                                execution_scope: None,
                                memory_scope: None,
                                semantics: u32::try_from(*ordering).unwrap_or(0),
                            },
                        ),
                    ));
                }
                Instruction::Call { callee, args, .. } => {
                    let name = super::emit::callee_name(&module, *callee).unwrap_or_default();
                    if let Some((kind, signature)) =
                        air_barrier_signature(&module, &snapshot, name, args)
                    {
                        actions.push((index, TraceAction::Barrier(kind, signature)));
                    }
                }
                _ => {}
            }
        }
    }
    let has_subgroup = points.iter().any(|point| point.subgroup.is_some());
    let lane_point = if workgroup_scope.is_some() && has_subgroup {
        let point = points.len();
        points.push(TracePoint {
            result_id: point as u32,
            instruction: "air.thread_index_in_simdgroup".to_owned(),
            kind: ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: TraceAccess::Value,
            role: TraceRole::SubgroupLane,
            subgroup: None,
            source: None,
        });
        Some(point)
    } else {
        None
    };
    if points.is_empty() {
        return Err(metal(format!(
            "Metal shader function {function} has no traceable scalar values"
        )));
    }

    let atomic_add = if workgroup_scope.is_some() {
        Some(declare_atomic_add(&mut module, &types)?)
    } else {
        None
    };
    let mut int_values: Vec<i64> = vec![0, 1, 2, 3, 4, 16];
    for word in 0..=RECORD_WORDS {
        int_values.push(i64::from(word));
    }
    int_values.push(i64::from(capacity));
    let scratch_base = (i64::from(capacity) + 1) * i64::from(RECORD_WORDS);
    int_values.push(scratch_base);
    int_values.push(i32_value(u32::MAX));
    int_values.push(i64::from(capacity) * i64::from(RECORD_WORDS));
    if workgroup_scope.is_some() {
        int_values.push(i32_value(BARRIER_TAG));
        int_values.push(i64::from(RECORD_WORDS));
        for word in 0..=RECORD_WORDS {
            int_values.push(i64::from(word));
        }
        for (_, action) in &actions {
            if let TraceAction::Barrier(kind, signature) = *action {
                int_values.push(i32_value(kind.wire()));
                int_values.push(i32_value(
                    signature
                        .execution_scope
                        .map_or(0, |scope| scope.wrapping_add(1)),
                ));
                int_values.push(i32_value(
                    signature
                        .memory_scope
                        .map_or(0, |scope| scope.wrapping_add(1)),
                ));
                int_values.push(i32_value(signature.semantics));
            }
        }
    }
    for point in &points {
        int_values.push(i64::from(point.result_id));
    }
    for param_index in old_param_count..old_param_count + new_param_types.len() as u32 + 1 {
        int_values.push(i64::from(param_index));
    }
    int_values.push(i32_value(buffer_index));
    match scope {
        TraceScope::Invocation(invocation) => match invocation {
            Invocation::Vertex { vertex, instance } => {
                int_values.push(i32_value(vertex));
                int_values.push(i32_value(instance));
            }
            Invocation::Fragment { x, y } => {
                int_values.push(i32_value(x));
                int_values.push(i32_value(y));
            }
            Invocation::Compute { x, y, z }
            | Invocation::Object { x, y, z }
            | Invocation::Mesh { x, y, z }
            | Invocation::Tile { x, y, z } => {
                int_values.push(i32_value(x));
                int_values.push(i32_value(y));
                int_values.push(i32_value(z));
            }
            _ => {}
        },
        TraceScope::Workgroup { workgroup } => {
            for coordinate in workgroup {
                int_values.push(i32_value(coordinate));
            }
        }
    }
    int_values.sort_unstable();
    int_values.dedup();
    ensure_i32_constants(&mut module, &int_values)?;
    ensure_constant(
        &mut module,
        types.i1,
        Constant::Integer { value: 1, width: 1 },
    )?;
    let needs_64 = points.iter().any(|point| {
        matches!(
            point.kind,
            ScalarKind::Int64 | ScalarKind::Uint64 | ScalarKind::Float64
        )
    });
    if needs_64 {
        ensure_constant(
            &mut module,
            types.i64,
            Constant::Integer {
                value: 32,
                width: 64,
            },
        )?;
    }
    if let TraceScope::Invocation(Invocation::Fragment { x, y }) = scope {
        let x = x as f32;
        let y = y as f32;
        for value in [x, x + 1.0, y, y + 1.0] {
            ensure_constant(
                &mut module,
                types.float,
                Constant::Float {
                    bits: u64::from(value.to_bits()),
                    width: 32,
                },
            )?;
        }
    }

    let mut params = vec![types.ptr1];
    params.extend(new_param_types.iter().copied());
    let arg_ids = module.append_parameters(global_index, params)?;
    let buffer_arg = arg_ids[0];
    append_argument_metadata(
        &mut module,
        function,
        old_param_count,
        "air.buffer",
        Some(buffer_index),
        Access::ReadWrite,
        Some(1),
        "uint",
        "__lampas_trace_buffer",
    )?;
    let mut new_builtin_offset = 0u32;
    for (position, (kind, type_name)) in builtins.iter().enumerate() {
        if !builtin_is_new[position] {
            continue;
        }
        append_argument_metadata(
            &mut module,
            function,
            old_param_count + 1 + new_builtin_offset,
            kind,
            None,
            Access::None,
            None,
            type_name,
            "__lampas_trace_builtin",
        )?;
        new_builtin_offset += 1;
    }

    let module_count = module.module_value_count();
    let builtin_value = |param_index: u32, module: &Module| -> Result<(u32, u32)> {
        let ty = match module
            .types
            .get(module.globals[global_index].type_id as usize)
        {
            Some(Type::Function { params, .. }) => params
                .get(param_index as usize)
                .copied()
                .ok_or_else(|| metal("builtin parameter type is missing"))?,
            _ => return Err(metal("function type is missing")),
        };
        Ok((module_count + param_index, ty))
    };

    let mut editor = BodyEditor::new(&mut module, global_index)?;
    let zero = i32_id(editor.module, 0)?;
    let one = i32_id(editor.module, 1)?;
    let two = i32_id(editor.module, 2)?;
    let true_i1 = i1_id(editor.module, 1)?;
    let i32_ty = types.i32;
    let i1_ty = types.i1;
    let ptr1 = types.ptr1;
    let capacity_id = i32_id(editor.module, i64::from(capacity))?;
    let sixteen = i32_id(editor.module, i64::from(RECORD_WORDS))?;
    let scratch_id = i32_id(
        editor.module,
        if workgroup_scope.is_some() {
            i64::from(capacity) * i64::from(RECORD_WORDS)
        } else {
            scratch_base
        },
    )?;
    let shift32 = if needs_64 {
        Some(i64_id(editor.module, 32)?)
    } else {
        None
    };

    let mut setup = Code::new();
    let mut local_counter_marker = None;
    let mut workgroup_counter_marker = None;
    let mut invocation_marker = None;
    let mut guard_marker: Option<u32> = None;
    let combine = |code: &mut Code, current: Option<u32>, condition: u32| -> u32 {
        match current {
            None => condition,
            Some(previous) => code.binop(BinopKind::And, i1_ty, previous, condition),
        }
    };
    if let Some(workgroup) = workgroup_scope {
        if local_counter_marker.is_none() {
            let position = builtins
                .iter()
                .position(|(name, _)| *name == "air.threadgroup_position_in_grid")
                .ok_or_else(|| metal("workgroup builtin is missing"))?;
            let (value, ty) = builtin_value(builtin_param_indexes[position], editor.module)?;
            let components = match editor.module.types.get(ty as usize) {
                Some(Type::Vector { count, .. }) => *count as usize,
                _ => 1,
            };
            let element_ty = match editor.module.types.get(ty as usize) {
                Some(Type::Vector { element, .. }) => *element,
                _ => ty,
            };
            for (axis, coordinate) in workgroup.into_iter().enumerate() {
                if axis >= components {
                    if coordinate != 0 {
                        return Err(metal(
                            "shader trace workgroup coordinate is outside the shader grid width",
                        ));
                    }
                    continue;
                }
                let lane = if components == 1 {
                    value
                } else {
                    let index_const = i32_id(editor.module, axis as i64)?;
                    setup.extract_element(value, index_const, element_ty)
                };
                let target_id = i32_id(editor.module, i32_value(coordinate))?;
                let condition = setup.cmp(32, element_ty, lane, target_id, i1_ty, false);
                guard_marker = Some(combine(&mut setup, guard_marker, condition));
            }
            let tid_position = builtins
                .iter()
                .position(|(name, _)| *name == "air.thread_index_in_threadgroup")
                .ok_or_else(|| metal("thread index builtin is missing"))?;
            let (tid_value, _) = builtin_value(builtin_param_indexes[tid_position], editor.module)?;
            invocation_marker = Some(setup.binop(BinopKind::Add, i32_ty, tid_value, one));
            let counter_index = i32_id(
                editor.module,
                (i64::from(capacity) + 1) * i64::from(RECORD_WORDS),
            )?;
            workgroup_counter_marker = Some(setup.gep(i32_ty, ptr1, buffer_arg, &[counter_index]));
            if let Some(lane_point) = lane_point {
                let guard = guard_marker.ok_or_else(|| metal("trace guard is missing"))?;
                let lane_position = builtins
                    .iter()
                    .position(|(name, _)| *name == "air.thread_index_in_simdgroup")
                    .ok_or_else(|| metal("simdgroup lane builtin is missing"))?;
                let (lane_value, _) =
                    builtin_value(builtin_param_indexes[lane_position], editor.module)?;
                let (callee, atomic_ty) =
                    atomic_add.ok_or_else(|| metal("atomic add helper is missing"))?;
                let counter_ptr = workgroup_counter_marker
                    .ok_or_else(|| metal("workgroup trace counter is missing"))?;
                let add = setup.select(guard, one, zero, i32_ty);
                let count = setup.call(
                    atomic_ty,
                    callee,
                    vec![counter_ptr, add, zero, two, true_i1],
                    Some(i32_ty),
                );
                let lt = setup.cmp(36, i32_ty, count, capacity_id, i1_ty, false);
                let slot = setup.select(lt, count, capacity_id, i32_ty);
                let base = setup.binop(BinopKind::Mul, i32_ty, slot, sixteen);
                let point_id = i32_id(editor.module, i64::from(lane_point as u32))?;
                let writer = PointWriter {
                    module: editor.module,
                    i32_ty,
                    i64_ty: types.i64,
                    f32_ty: types.float,
                    ptr1,
                    buffer_arg,
                    base,
                    cond: guard,
                    scratch: scratch_id,
                    shift32: shift32.unwrap_or(zero),
                    kind: ScalarKind::Uint32,
                    value_ty: i32_ty,
                };
                writer.write_word(&mut setup, 0, point_id)?;
                writer.write_word(&mut setup, 1, invocation_marker.expect("invocation"))?;
                writer.write_word(&mut setup, 2, lane_value)?;
            }
        }
    } else {
        let counter_marker = setup.alloca(i32_ty, i32_ty, one, types.ptr0);
        setup.store(zero, counter_marker);
        local_counter_marker = Some(counter_marker);
        let invocation = match scope {
            TraceScope::Invocation(invocation) => invocation,
            TraceScope::Workgroup { .. } => unreachable!("handled above"),
        };
        match invocation {
            Invocation::Vertex { vertex, instance } => {
                for (position, target) in [("air.vertex_id", vertex), ("air.instance_id", instance)]
                {
                    let index = builtins
                        .iter()
                        .position(|(name, _)| *name == position)
                        .ok_or_else(|| metal("vertex builtin is missing"))?;
                    let (value, ty) = builtin_value(builtin_param_indexes[index], editor.module)?;
                    let element_ty = match editor.module.types.get(ty as usize) {
                        Some(Type::Vector { element, .. }) => *element,
                        _ => ty,
                    };
                    let lane = if matches!(
                        editor.module.types.get(ty as usize),
                        Some(Type::Vector { .. })
                    ) {
                        let axis = i32_id(editor.module, 0)?;
                        setup.extract_element(value, axis, element_ty)
                    } else {
                        value
                    };
                    let target_id = i32_id(editor.module, i32_value(target))?;
                    let condition = setup.cmp(32, element_ty, lane, target_id, i1_ty, false);
                    guard_marker = Some(combine(&mut setup, guard_marker, condition));
                }
            }
            Invocation::Fragment { x, y } => {
                let (value, ty) = builtin_value(builtin_param_indexes[0], editor.module)?;
                let element_ty = match editor.module.types.get(ty as usize) {
                    Some(Type::Vector { element, .. }) => *element,
                    _ => types.float,
                };
                let ix = i32_id(editor.module, 0)?;
                let iy = i32_id(editor.module, 1)?;
                let px = setup.extract_element(value, ix, element_ty);
                let py = setup.extract_element(value, iy, element_ty);
                let x0 = float_id(editor.module, x as f32)?;
                let x1 = float_id(editor.module, x as f32 + 1.0)?;
                let y0 = float_id(editor.module, y as f32)?;
                let y1 = float_id(editor.module, y as f32 + 1.0)?;
                let ax = setup.cmp(3, element_ty, px, x0, i1_ty, true);
                let bx = setup.cmp(4, element_ty, px, x1, i1_ty, true);
                let ay = setup.cmp(3, element_ty, py, y0, i1_ty, true);
                let by = setup.cmp(4, element_ty, py, y1, i1_ty, true);
                guard_marker = Some(combine(&mut setup, None, ax));
                guard_marker = Some(combine(&mut setup, guard_marker, bx));
                guard_marker = Some(combine(&mut setup, guard_marker, ay));
                guard_marker = Some(combine(&mut setup, guard_marker, by));
            }
            Invocation::Compute { x, y, z }
            | Invocation::Object { x, y, z }
            | Invocation::Mesh { x, y, z }
            | Invocation::Tile { x, y, z } => {
                let (value, ty) = builtin_value(builtin_param_indexes[0], editor.module)?;
                let components = match editor.module.types.get(ty as usize) {
                    Some(Type::Vector { count, .. }) => *count as usize,
                    _ => 1,
                };
                let element_ty = match editor.module.types.get(ty as usize) {
                    Some(Type::Vector { element, .. }) => *element,
                    _ => ty,
                };
                for (axis, coordinate) in [x, y, z].into_iter().enumerate() {
                    if axis >= components {
                        if coordinate != 0 {
                            return Err(metal(
                                "shader trace invocation coordinate is outside the shader grid width",
                            ));
                        }
                        continue;
                    }
                    let lane = if components == 1 {
                        value
                    } else {
                        let index_const = i32_id(editor.module, axis as i64)?;
                        setup.extract_element(value, index_const, element_ty)
                    };
                    let target_id = i32_id(editor.module, i32_value(coordinate))?;
                    let condition = setup.cmp(32, element_ty, lane, target_id, i1_ty, false);
                    guard_marker = Some(combine(&mut setup, guard_marker, condition));
                }
            }
            _ => return Err(metal("unsupported trace invocation stage")),
        }
    }
    let guard_marker = guard_marker.ok_or_else(|| metal("trace guard is missing"))?;
    let setup_len = setup.items.len();
    let setup_results = editor.insert(0, setup)?;
    let guard_id = resolve_inserted(&setup_results, guard_marker)?;
    let local_counter_ptr = local_counter_marker
        .map(|marker| resolve_inserted(&setup_results, marker))
        .transpose()?;
    let workgroup_counter_ptr = workgroup_counter_marker
        .map(|marker| resolve_inserted(&setup_results, marker))
        .transpose()?;
    let invocation_id = invocation_marker
        .map(|marker| resolve_inserted(&setup_results, marker))
        .transpose()?;

    actions.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    for (original_index, action) in actions {
        let current_index = original_index + setup_len;
        let mut capture = Code::new();
        let record_base = |code: &mut Code| -> Result<(u32, u32)> {
            if let Some(counter_ptr) = workgroup_counter_ptr {
                let (callee, atomic_ty) =
                    atomic_add.ok_or_else(|| metal("atomic add helper is missing"))?;
                let add = code.select(guard_id, one, zero, i32_ty);
                let count = code.call(
                    atomic_ty,
                    callee,
                    vec![counter_ptr, add, zero, two, true_i1],
                    Some(i32_ty),
                );
                let lt = code.cmp(36, i32_ty, count, capacity_id, i1_ty, false);
                let slot = code.select(lt, count, capacity_id, i32_ty);
                let base = code.binop(BinopKind::Mul, i32_ty, slot, sixteen);
                Ok((base, guard_id))
            } else {
                let counter_ptr =
                    local_counter_ptr.ok_or_else(|| metal("local trace counter is missing"))?;
                let count = code.load(i32_ty, counter_ptr);
                let le = code.cmp(37, i32_ty, count, capacity_id, i1_ty, false);
                let cond = code.binop(BinopKind::And, i1_ty, guard_id, le);
                let lt = code.cmp(36, i32_ty, count, capacity_id, i1_ty, false);
                let slot = code.select(lt, count, capacity_id, i32_ty);
                let base = code.binop(BinopKind::Mul, i32_ty, slot, sixteen);
                Ok((base, cond))
            }
        };
        match action {
            TraceAction::Result(point_id) => {
                let point = points
                    .get(point_id)
                    .cloned()
                    .ok_or_else(|| metal("trace point disappeared"))?;
                let point_value = editor
                    .module
                    .function_body(global_index)
                    .ok_or_else(|| metal("function body is missing"))?
                    .instruction_values
                    .get(current_index)
                    .copied()
                    .flatten()
                    .ok_or_else(|| metal("trace point value is missing"))?;
                let result_ty = {
                    let body = editor
                        .module
                        .function_body(global_index)
                        .ok_or_else(|| metal("function body is missing"))?;
                    let module_count = editor.module.module_value_count();
                    body.local_types
                        .get((point_value - module_count) as usize)
                        .copied()
                        .ok_or_else(|| metal("trace point type is missing"))?
                };
                let (point_kind, components, element_ty) = traceable_type(editor.module, result_ty)
                    .ok_or_else(|| metal("trace point type is not traceable"))?;
                let (base, cond) = record_base(&mut capture)?;
                let writer = PointWriter {
                    module: editor.module,
                    i32_ty,
                    i64_ty: types.i64,
                    f32_ty: types.float,
                    ptr1,
                    buffer_arg,
                    base,
                    cond,
                    scratch: scratch_id,
                    shift32: shift32.unwrap_or(zero),
                    kind: point_kind,
                    value_ty: element_ty,
                };
                let point_index_id = i32_id(writer.module, i64::from(point.result_id))?;
                writer.write_word(&mut capture, 0, point_index_id)?;
                if let Some(invocation) = invocation_id {
                    writer.write_word(&mut capture, 1, invocation)?;
                }
                let mut word = PAYLOAD_WORD;
                if components == 1 {
                    writer.component(&mut capture, &mut word, point_value)?;
                } else {
                    for component in 0..components {
                        let index_id = i32_id(writer.module, i64::from(component))?;
                        let element = capture.extract_element(point_value, index_id, element_ty);
                        writer.component(&mut capture, &mut word, element)?;
                    }
                }
                if word > RECORD_WORDS {
                    return Err(metal(format!(
                        "Metal trace point {} payload exceeds the record size",
                        point.result_id
                    )));
                }
                if let Some(counter_ptr) = local_counter_ptr {
                    let count = capture.load(i32_ty, counter_ptr);
                    let next_count = capture.binop(BinopKind::Add, i32_ty, count, one);
                    capture.store(next_count, counter_ptr);
                }
                editor.insert(current_index + 1, capture)?;
            }
            TraceAction::Operand {
                point: point_id,
                value,
                element_ty,
            } => {
                let point = points
                    .get(point_id)
                    .cloned()
                    .ok_or_else(|| metal("trace point disappeared"))?;
                let (base, cond) = record_base(&mut capture)?;
                let writer = PointWriter {
                    module: editor.module,
                    i32_ty,
                    i64_ty: types.i64,
                    f32_ty: types.float,
                    ptr1,
                    buffer_arg,
                    base,
                    cond,
                    scratch: scratch_id,
                    shift32: shift32.unwrap_or(zero),
                    kind: point.kind,
                    value_ty: element_ty,
                };
                let point_index_id = i32_id(writer.module, i64::from(point.result_id))?;
                writer.write_word(&mut capture, 0, point_index_id)?;
                if let Some(invocation) = invocation_id {
                    writer.write_word(&mut capture, 1, invocation)?;
                }
                let mut word = PAYLOAD_WORD;
                if point.components == 1 {
                    writer.component(&mut capture, &mut word, value)?;
                } else {
                    for component in 0..point.components {
                        let index_id = i32_id(writer.module, i64::from(component))?;
                        let element = capture.extract_element(value, index_id, element_ty);
                        writer.component(&mut capture, &mut word, element)?;
                    }
                }
                if word > RECORD_WORDS {
                    return Err(metal(format!(
                        "Metal trace point {} payload exceeds the record size",
                        point.result_id
                    )));
                }
                if let Some(counter_ptr) = local_counter_ptr {
                    let count = capture.load(i32_ty, counter_ptr);
                    let next_count = capture.binop(BinopKind::Add, i32_ty, count, one);
                    capture.store(next_count, counter_ptr);
                }
                editor.insert(current_index + 1, capture)?;
            }
            TraceAction::Store(point_id) => {
                let point = points
                    .get(point_id)
                    .cloned()
                    .ok_or_else(|| metal("trace point disappeared"))?;
                let instruction = editor
                    .module
                    .function_body(global_index)
                    .ok_or_else(|| metal("function body is missing"))?
                    .instructions
                    .get(current_index)
                    .cloned()
                    .ok_or_else(|| metal("trace store instruction is missing"))?;
                let Instruction::Store { value, .. } = instruction else {
                    continue;
                };
                let value_ty = {
                    let body = editor
                        .module
                        .function_body(global_index)
                        .ok_or_else(|| metal("function body is missing"))?;
                    editor
                        .module
                        .value_type(Some(body), value)
                        .ok_or_else(|| metal("trace store value type is missing"))?
                };
                let (point_kind, components, element_ty) = traceable_type(editor.module, value_ty)
                    .ok_or_else(|| metal("trace store value is not traceable"))?;
                let (base, cond) = record_base(&mut capture)?;
                let writer = PointWriter {
                    module: editor.module,
                    i32_ty,
                    i64_ty: types.i64,
                    f32_ty: types.float,
                    ptr1,
                    buffer_arg,
                    base,
                    cond,
                    scratch: scratch_id,
                    shift32: shift32.unwrap_or(zero),
                    kind: point_kind,
                    value_ty: element_ty,
                };
                let point_index_id = i32_id(writer.module, i64::from(point.result_id))?;
                writer.write_word(&mut capture, 0, point_index_id)?;
                if let Some(invocation) = invocation_id {
                    writer.write_word(&mut capture, 1, invocation)?;
                }
                let mut word = PAYLOAD_WORD;
                if components == 1 {
                    writer.component(&mut capture, &mut word, value)?;
                } else {
                    for component in 0..components {
                        let index_id = i32_id(writer.module, i64::from(component))?;
                        let element = capture.extract_element(value, index_id, element_ty);
                        writer.component(&mut capture, &mut word, element)?;
                    }
                }
                editor.insert(current_index + 1, capture)?;
            }
            TraceAction::Barrier(kind, signature) => {
                let (base, cond) = record_base(&mut capture)?;
                let writer = PointWriter {
                    module: editor.module,
                    i32_ty,
                    i64_ty: types.i64,
                    f32_ty: types.float,
                    ptr1,
                    buffer_arg,
                    base,
                    cond,
                    scratch: scratch_id,
                    shift32: shift32.unwrap_or(zero),
                    kind: ScalarKind::Uint32,
                    value_ty: i32_ty,
                };
                let tag = i32_id(writer.module, i32_value(BARRIER_TAG))?;
                let kind_wire = i32_id(writer.module, i32_value(kind.wire()))?;
                let execution = i32_id(
                    writer.module,
                    i32_value(
                        signature
                            .execution_scope
                            .map_or(0, |scope| scope.wrapping_add(1)),
                    ),
                )?;
                let memory = i32_id(
                    writer.module,
                    i32_value(
                        signature
                            .memory_scope
                            .map_or(0, |scope| scope.wrapping_add(1)),
                    ),
                )?;
                let semantics = i32_id(writer.module, i32_value(signature.semantics))?;
                writer.write_word(&mut capture, 0, tag)?;
                if let Some(invocation) = invocation_id {
                    writer.write_word(&mut capture, 1, invocation)?;
                }
                writer.write_word(&mut capture, 2, kind_wire)?;
                writer.write_word(&mut capture, 3, execution)?;
                writer.write_word(&mut capture, 4, memory)?;
                writer.write_word(&mut capture, 5, semantics)?;
                editor.insert(current_index + 1, capture)?;
            }
        }
    }
    let encoded = super::encode(editor.module)?;
    let (buffer_bytes, counter_offset) = if workgroup_scope.is_some() {
        (
            u64::from(capacity + 2) * u64::from(crate::trace::RECORD_BYTES),
            Some(u64::from(capacity + 1) * u64::from(crate::trace::RECORD_BYTES)),
        )
    } else {
        (
            u64::from(capacity + 2) * u64::from(crate::trace::RECORD_BYTES),
            None,
        )
    };
    Ok(TraceInstrumented {
        bitcode: encoded,
        points,
        buffer_index,
        capacity,
        buffer_bytes,
        counter_offset,
    })
}

pub struct CountsInstrumented {
    pub bitcode: Vec<u8>,
    pub layout: Plan,
    pub buffer_index: u32,
}

pub fn instrument_counts(
    bitcode: &[u8],
    function: &str,
    stage: TraceStage,
    reserved_buffers: &[u32],
) -> Result<CountsInstrumented> {
    validate_stage(stage, "instrumentation")?;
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
    let buffer_index = choose_buffer_index(&entry, reserved_buffers)?;
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| {
            metal(format!(
                "Metal function {function} has no AIR function body"
            ))
        })?
        .clone();
    let lines = super::instruction_lines(&module, &snapshot);
    let old_param_count = match module
        .types
        .get(module.globals[global_index].type_id as usize)
    {
        Some(Type::Function { params, .. }) => params.len() as u32,
        _ => return Err(metal("function type is missing")),
    };
    let types = prepare_types(&mut module);
    let (callee, atomic_ty) = declare_atomic_add(&mut module, &types)?;

    let mut plan = Plan::default();
    let mut insertions: Vec<(usize, u32)> = Vec::new();
    let instructions = &snapshot.instructions;
    let mut block_start = 0usize;
    while block_start < instructions.len() {
        let mut block_end = block_start;
        while block_end < instructions.len() && !instructions[block_end].is_terminator() {
            block_end += 1;
        }
        if block_end < instructions.len() {
            block_end += 1;
        }
        let block_lines: Vec<(String, Option<crate::debug::SourceLocation>)> = (block_start
            ..block_end)
            .map(|index| {
                (
                    lines[index].clone(),
                    snapshot.instruction_sources.get(index).cloned().flatten(),
                )
            })
            .collect();
        let block_index = plan.append_located_block(block_lines);
        let mut insert_at = block_start;
        while insert_at < block_end && matches!(instructions[insert_at], Instruction::Phi { .. }) {
            insert_at += 1;
        }
        insertions.push((insert_at, block_index));
        block_start = block_end;
    }
    if plan.blocks.is_empty() {
        return Err(metal(format!(
            "Metal shader function {function} has no executable blocks"
        )));
    }
    let mut int_values: Vec<i64> = vec![0, 1, 2, 4];
    int_values.push(i64::from(input_param_index(old_param_count, 0)));
    int_values.push(i32_value(buffer_index));
    for block in &plan.blocks {
        int_values.push(i64::from(block.index));
    }
    int_values.sort_unstable();
    int_values.dedup();
    ensure_i32_constants(&mut module, &int_values)?;
    ensure_constant(
        &mut module,
        types.i1,
        Constant::Integer { value: 1, width: 1 },
    )?;
    let arg_ids = module.append_parameters(global_index, vec![types.ptr1])?;
    let buffer_arg = arg_ids[0];
    append_argument_metadata(
        &mut module,
        function,
        old_param_count,
        "air.buffer",
        Some(buffer_index),
        Access::ReadWrite,
        Some(1),
        "uint",
        "__lampas_count_buffer",
    )?;
    let mut editor = BodyEditor::new(&mut module, global_index)?;
    let zero = i32_id(editor.module, 0)?;
    let one = i32_id(editor.module, 1)?;
    let two = i32_id(editor.module, 2)?;
    let true_i1 = i1_id(editor.module, 1)?;
    let mut blocks = insertions.clone();
    blocks.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    for (position, block_index) in blocks {
        let mut code = Code::new();
        let counter = i32_id(editor.module, i64::from(block_index))?;
        let pointer = code.gep(types.i32, types.ptr1, buffer_arg, &[counter]);
        code.call(
            atomic_ty,
            callee,
            vec![pointer, one, zero, two, true_i1],
            Some(types.i32),
        );
        editor.insert(position, code)?;
    }
    let encoded = super::encode(editor.module)?;
    Ok(CountsInstrumented {
        bitcode: encoded,
        layout: plan,
        buffer_index,
    })
}

fn input_param_index(old: u32, offset: u32) -> u32 {
    old + offset
}

fn i1_id(module: &Module, value: i64) -> Result<u32> {
    let ty = module
        .type_index(&Type::Integer(1))
        .ok_or_else(|| metal("i1 type is missing"))?;
    constant_id(module, ty, &Constant::Integer { value, width: 1 })
}
