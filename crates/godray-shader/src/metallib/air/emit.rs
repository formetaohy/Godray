use std::collections::BTreeSet;

use crate::error::{Error, Result};
use crate::interface::{ScalarKind as InterfaceScalarKind, ScalarType};
use crate::message::MessageFormatArgument;
use crate::trace::{ScalarKind, TraceStage};

use super::build::Code;
use super::interface::EntryPoint;
use super::ir::*;

pub(crate) const MAX_BUFFER_INDEX: u32 = 30;
pub const ATOMIC_ADD: &str = "air.atomic.global.add.u.i32";
pub const NEW_RESULT: u32 = 0x8000_0000;

pub fn metal(message: impl Into<String>) -> Error {
    Error::MetallibUnsupported(message.into())
}

#[derive(Clone, Copy)]
pub struct Types {
    pub i1: u32,
    pub i8: u32,
    pub i16: u32,
    pub i32: u32,
    pub i64: u32,
    pub f16: u32,
    pub f32: u32,
    pub f64: u32,
    pub ptr1_i8: u32,
}

pub fn prepare_types(module: &mut Module) -> Types {
    let i1 = module.ensure_type(Type::Integer(1));
    let i8 = module.ensure_type(Type::Integer(8));
    let i16 = module.ensure_type(Type::Integer(16));
    let i32 = module.ensure_type(Type::Integer(32));
    let i64 = module.ensure_type(Type::Integer(64));
    let f16 = module.ensure_type(Type::Half);
    let f32 = module.ensure_type(Type::Float);
    let f64 = module.ensure_type(Type::Double);
    let ptr1_i8 = module.ensure_type(Type::TypedPointer {
        pointee: i8,
        address_space: 1,
    });
    Types {
        i1,
        i8,
        i16,
        i32,
        i64,
        f16,
        f32,
        f64,
        ptr1_i8,
    }
}

pub fn pointer_type(module: &mut Module, pointee: u32, address_space: u32) -> u32 {
    module.ensure_type(Type::TypedPointer {
        pointee,
        address_space,
    })
}

pub fn ensure_i32_constants(module: &mut Module, values: &[i64]) -> Result<()> {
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

pub fn ensure_i1_constant(module: &mut Module) -> Result<()> {
    let ty = module.ensure_type(Type::Integer(1));
    let constant = Constant::Integer { value: 1, width: 1 };
    if !module
        .constants
        .iter()
        .any(|entry| entry.ty == ty && entry.constant == constant)
    {
        module.append_constants(vec![ConstantEntry { ty, constant }])?;
    }
    Ok(())
}

pub fn ensure_common_constants(module: &mut Module, extra: &[i64]) -> Result<()> {
    ensure_i1_constant(module)?;
    let mut values = BTreeSet::new();
    for value in 0..=64i64 {
        values.insert(value);
    }
    for value in extra {
        values.insert(*value);
    }
    let list: Vec<i64> = values.into_iter().collect();
    ensure_i32_constants(module, &list)
}

pub fn constant_id(module: &Module, ty: u32, constant: &Constant) -> Result<u32> {
    module
        .constants
        .iter()
        .position(|entry| entry.ty == ty && &entry.constant == constant)
        .map(|index| (module.globals.len() + index) as u32)
        .ok_or_else(|| metal("instrumentation constant is missing"))
}

pub fn i32_id(module: &Module, value: i64) -> Result<u32> {
    let ty = module
        .type_index(&Type::Integer(32))
        .ok_or_else(|| metal("i32 type is missing"))?;
    constant_id(module, ty, &Constant::Integer { value, width: 32 })
}

pub fn i64_id(module: &Module, value: i64) -> Result<u32> {
    let ty = module
        .type_index(&Type::Integer(64))
        .ok_or_else(|| metal("i64 type is missing"))?;
    constant_id(module, ty, &Constant::Integer { value, width: 64 })
}

pub fn bool_id(module: &Module, value: bool) -> Result<u32> {
    let ty = module
        .type_index(&Type::Integer(1))
        .ok_or_else(|| metal("i1 type is missing"))?;
    constant_id(
        module,
        ty,
        &Constant::Integer {
            value: i64::from(value),
            width: 1,
        },
    )
}

pub fn metadata_int(module: &mut Module, value: i64) -> Result<MdRef> {
    let constant = i32_id(module, value)?;
    Ok(module.i32_metadata(constant))
}

pub enum AddedArgument<'a> {
    Buffer {
        location: u32,
        type_name: &'a str,
        arg_name: &'a str,
    },
    Builtin {
        kind: &'a str,
        type_name: &'a str,
        arg_name: &'a str,
    },
}

pub fn append_arguments(
    module: &mut Module,
    function: &str,
    global_index: usize,
    old_count: u32,
    params: &[u32],
    metadata: &[AddedArgument<'_>],
) -> Result<Vec<u32>> {
    if params.len() != metadata.len() {
        return Err(metal("instrumentation argument metadata is inconsistent"));
    }
    if params.is_empty() {
        return Ok(Vec::new());
    }
    let mut ints = vec![0i64, 1];
    for (offset, entry) in metadata.iter().enumerate() {
        ints.push(i64::from(old_count + offset as u32));
        if let AddedArgument::Buffer { location, .. } = entry {
            ints.push(i64::from(*location));
            ints.push(1);
        }
    }
    ensure_i32_constants(module, &ints)?;
    let ids = module.append_parameters(global_index, params.to_vec())?;
    for (offset, entry) in metadata.iter().enumerate() {
        let param_index = old_count + offset as u32;
        let mut operands = vec![metadata_int(module, i64::from(param_index))?];
        match entry {
            AddedArgument::Buffer {
                location,
                type_name,
                arg_name,
            } => {
                operands.push(module.metadata_string("air.buffer"));
                operands.push(module.metadata_string("air.location_index"));
                operands.push(metadata_int(module, i64::from(*location))?);
                operands.push(metadata_int(module, 1)?);
                operands.push(module.metadata_string("air.read_write"));
                operands.push(module.metadata_string("air.address_space"));
                operands.push(metadata_int(module, 1)?);
                let type_key = module.metadata_string("air.arg_type_name");
                let type_value = module.metadata_string(type_name);
                let name_key = module.metadata_string("air.arg_name");
                let name_value = module.metadata_string(arg_name);
                operands.extend([type_key, type_value, name_key, name_value]);
            }
            AddedArgument::Builtin {
                kind,
                type_name,
                arg_name,
            } => {
                operands.push(module.metadata_string(kind));
                let type_key = module.metadata_string("air.arg_type_name");
                let type_value = module.metadata_string(type_name);
                let name_key = module.metadata_string("air.arg_name");
                let name_value = module.metadata_string(arg_name);
                operands.extend([type_key, type_value, name_key, name_value]);
            }
        }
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
    }
    Ok(ids)
}

pub fn callee_name(module: &Module, callee: u32) -> Option<&str> {
    match module.value_kinds.get(callee as usize)? {
        ValueKind::Global(index) => {
            let global = module.globals.get(*index)?;
            (global.kind == GlobalKind::Function).then_some(global.name.as_str())
        }
        _ => None,
    }
}

pub fn choose_buffer_index(entry: &EntryPoint, reserved: &[u32]) -> Result<u32> {
    let mut used = BTreeSet::new();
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

pub fn old_param_count(module: &Module, global_index: usize) -> Result<u32> {
    match module
        .types
        .get(module.globals[global_index].type_id as usize)
    {
        Some(Type::Function { params, .. }) => Ok(params.len() as u32),
        _ => Err(metal("function type is missing")),
    }
}

pub fn validate_stage(stage: TraceStage, label: &str) -> Result<()> {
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

pub fn declare_atomic_add(module: &mut Module, types: &Types) -> Result<(u32, u32)> {
    let ptr1_i32 = module.ensure_type(Type::TypedPointer {
        pointee: types.i32,
        address_space: 1,
    });
    let function_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: types.i32,
        params: vec![ptr1_i32, types.i32, types.i32, types.i32, types.i1],
    });
    if let Some(index) = module
        .globals
        .iter()
        .position(|global| global.kind == GlobalKind::Function && global.name == ATOMIC_ADD)
    {
        return Ok((index as u32, function_ty));
    }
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

pub fn resolve_inserted(results: &[u32], marker: u32) -> Result<u32> {
    let ordinal = (marker & !NEW_RESULT) as usize;
    results
        .get(ordinal)
        .copied()
        .ok_or_else(|| metal("instrumentation value marker is out of range"))
}

pub fn call_atomic_add(
    module: &Module,
    code: &mut Code,
    types: &Types,
    callee: u32,
    atomic_ty: u32,
    buffer_arg: u32,
) -> Result<u32> {
    let ptr1_i32 = module
        .type_index(&Type::TypedPointer {
            pointee: types.i32,
            address_space: 1,
        })
        .ok_or_else(|| metal("i32 device pointer type is missing"))?;
    let pointer = code.cast(11, ptr1_i32, buffer_arg);
    let one = i32_id(module, 1)?;
    let zero = i32_id(module, 0)?;
    let two = i32_id(module, 2)?;
    let old = bool_id(module, true)?;
    Ok(code.call(
        atomic_ty,
        callee,
        vec![pointer, one, zero, two, old],
        Some(types.i32),
    ))
}

pub fn binop_add(module: &Module, code: &mut Code, ty: u32, lhs: u32, rhs: i64) -> Result<u32> {
    let constant = i32_id(module, rhs)?;
    Ok(code.binop(BinopKind::Add, ty, lhs, constant))
}

pub fn binop_mul(module: &Module, code: &mut Code, ty: u32, lhs: u32, rhs: i64) -> Result<u32> {
    let constant = i32_id(module, rhs)?;
    Ok(code.binop(BinopKind::Mul, ty, lhs, constant))
}

pub fn extract_element(
    module: &Module,
    code: &mut Code,
    vector: u32,
    element: u32,
    result_ty: u32,
) -> Result<u32> {
    let index = i32_id(module, i64::from(element))?;
    Ok(code.extract_element(vector, index, result_ty))
}

pub fn target_scalar(name: &str) -> Option<ScalarType> {
    let name = name.to_ascii_lowercase();
    let (kind, width, bits) = if name.contains("e4m3") || name.contains("fp8e4m3") {
        (InterfaceScalarKind::Float8E4M3, 8, 8)
    } else if name.contains("e5m2") || name.contains("fp8e5m2") {
        (InterfaceScalarKind::Float8E5M2, 8, 8)
    } else if name.contains("e8m0") || name.contains("ue8m0") {
        (InterfaceScalarKind::Float8E8M0, 8, 8)
    } else if name.contains("e2m3") || name.contains("fp6e2m3") {
        (InterfaceScalarKind::Float6E2M3, 6, 6)
    } else if name.contains("e3m2") || name.contains("fp6e3m2") {
        (InterfaceScalarKind::Float6E3M2, 6, 6)
    } else if name.contains("e2m1") || name.contains("fp4") {
        (InterfaceScalarKind::Float4E2M1, 4, 4)
    } else if name.contains("mxint8") {
        (InterfaceScalarKind::MxInt8, 8, 8)
    } else if name.contains("bfloat") || name.contains("bf16") {
        (InterfaceScalarKind::BFloat16, 16, 16)
    } else {
        return None;
    };
    let _ = bits;
    Some(ScalarType { kind, width })
}

pub fn llvm_scalar(module: &Module, ty: u32) -> Option<(ScalarType, u32)> {
    if let Some(Type::Target { name, .. }) = module.types.get(ty as usize) {
        return target_scalar(name).map(|scalar| (scalar, 1));
    }
    match module.types.get(ty as usize)? {
        Type::Integer(1) => Some((
            ScalarType {
                kind: InterfaceScalarKind::Bool,
                width: 8,
            },
            1,
        )),
        Type::Integer(8) => Some((
            ScalarType {
                kind: InterfaceScalarKind::UnsignedInt,
                width: 8,
            },
            1,
        )),
        Type::Integer(16) => Some((
            ScalarType {
                kind: InterfaceScalarKind::UnsignedInt,
                width: 16,
            },
            1,
        )),
        Type::Integer(32) => Some((
            ScalarType {
                kind: InterfaceScalarKind::UnsignedInt,
                width: 32,
            },
            1,
        )),
        Type::Integer(64) => Some((
            ScalarType {
                kind: InterfaceScalarKind::UnsignedInt,
                width: 64,
            },
            1,
        )),
        Type::Half => Some((
            ScalarType {
                kind: InterfaceScalarKind::Float,
                width: 16,
            },
            1,
        )),
        Type::BFloat => Some((
            ScalarType {
                kind: InterfaceScalarKind::BFloat16,
                width: 16,
            },
            1,
        )),
        Type::Float => Some((
            ScalarType {
                kind: InterfaceScalarKind::Float,
                width: 32,
            },
            1,
        )),
        Type::Double => Some((
            ScalarType {
                kind: InterfaceScalarKind::Float,
                width: 64,
            },
            1,
        )),
        Type::Vector {
            count,
            element,
            scalable: false,
        } => {
            let (scalar, components) = llvm_scalar(module, *element)?;
            if components != 1 || !(1..=16).contains(count) {
                return None;
            }
            Some((scalar, *count as u32))
        }
        _ => None,
    }
}

pub fn llvm_size_align(module: &Module, ty: u32, depth: u32) -> Result<(u32, u32)> {
    if depth > 32 {
        return Err(metal("AIR type nesting is too deep"));
    }
    Ok(match module.types.get(ty as usize) {
        Some(Type::Void) => (0, 1),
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
                .checked_mul(
                    u32::try_from(*count).map_err(|_| crate::error::Error::LayoutOverflow)?,
                )
                .ok_or(crate::error::Error::LayoutOverflow)?;
            let align = size.max(1).next_power_of_two().min(16).max(element_align);
            (size, align)
        }
        Some(Type::Array { count, element }) => {
            let (size, align) = llvm_size_align(module, *element, depth + 1)?;
            let total = size
                .checked_mul(
                    u32::try_from(*count).map_err(|_| crate::error::Error::LayoutOverflow)?,
                )
                .ok_or(crate::error::Error::LayoutOverflow)?;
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
                offset = offset
                    .checked_add(size)
                    .ok_or(crate::error::Error::LayoutOverflow)?;
            }
            if !packed {
                offset = offset.div_ceil(max_align) * max_align;
            }
            (offset, max_align)
        }
        Some(Type::Target { name, .. }) => {
            let scalar =
                target_scalar(name).ok_or_else(|| metal("AIR target type is not sized"))?;
            let size = scalar.size().max(1);
            (size, size.next_power_of_two().min(16))
        }
        _ => return Err(metal("AIR value type is not sized")),
    })
}

pub fn scalar_llvm_type(module: &mut Module, scalar: ScalarType) -> u32 {
    if scalar.kind == InterfaceScalarKind::Bool {
        return module.ensure_type(Type::Integer(32));
    }
    match scalar.kind {
        InterfaceScalarKind::Float => match scalar.width {
            16 => module.ensure_type(Type::Half),
            32 => module.ensure_type(Type::Float),
            _ => module.ensure_type(Type::Double),
        },
        InterfaceScalarKind::SignedInt | InterfaceScalarKind::UnsignedInt => {
            module.ensure_type(Type::Integer(scalar.width.max(8)))
        }
        InterfaceScalarKind::Bool => module.ensure_type(Type::Integer(32)),
        InterfaceScalarKind::BFloat16 => module.ensure_type(Type::BFloat),
        InterfaceScalarKind::Float8E4M3
        | InterfaceScalarKind::Float8E5M2
        | InterfaceScalarKind::Float6E2M3
        | InterfaceScalarKind::Float6E3M2
        | InterfaceScalarKind::Float4E2M1
        | InterfaceScalarKind::Float8E8M0
        | InterfaceScalarKind::MxInt8 => module.ensure_type(Type::Integer(8)),
    }
}

fn scalar_align_code(size: u32) -> u64 {
    match size {
        0 | 1 => 1,
        2 => 2,
        4 => 3,
        _ => 4,
    }
}

pub struct BufferWriter<'a> {
    pub module: &'a mut Module,
    pub types: Types,
    pub buffer: u32,
}

impl BufferWriter<'_> {
    fn byte_pointer(&self, code: &mut Code, offset: u32) -> u32 {
        code.gep(self.types.i8, self.types.ptr1_i8, self.buffer, &[offset])
    }

    fn store_typed(
        &mut self,
        code: &mut Code,
        byte_offset: u32,
        value: u32,
        target_ty: u32,
        size: u32,
    ) -> Result<()> {
        let ptr_ty = pointer_type(self.module, target_ty, 1);
        let byte_ptr = self.byte_pointer(code, byte_offset);
        let pointer = code.cast(11, ptr_ty, byte_ptr);
        code.store_aligned(value, pointer, scalar_align_code(size));
        Ok(())
    }

    fn convert_to(
        &mut self,
        code: &mut Code,
        value: u32,
        value_ty: u32,
        target: ScalarType,
    ) -> Result<(u32, u32)> {
        let target_ty = scalar_llvm_type(self.module, target);
        let actual = match self.module.types.get(value_ty as usize) {
            Some(Type::Integer(1)) => (InterfaceScalarKind::Bool, 1),
            Some(Type::Integer(width)) => (
                if target.kind == InterfaceScalarKind::SignedInt {
                    InterfaceScalarKind::SignedInt
                } else {
                    InterfaceScalarKind::UnsignedInt
                },
                *width,
            ),
            Some(Type::Half) => (InterfaceScalarKind::Float, 16),
            Some(Type::BFloat) => (InterfaceScalarKind::BFloat16, 16),
            Some(Type::Float) => (InterfaceScalarKind::Float, 32),
            Some(Type::Double) => (InterfaceScalarKind::Float, 64),
            _ => return Err(metal("instrumentation value is not a scalar")),
        };
        if target.kind == InterfaceScalarKind::Bool {
            let converted = match actual {
                (InterfaceScalarKind::Bool, _) => code.cast(1, target_ty, value),
                (_, 32) if self.module.types.get(value_ty as usize) == Some(&Type::Integer(32)) => {
                    value
                }
                (_, 8 | 16 | 32) => code.cast(1, target_ty, value),
                _ => return Err(metal("instrumentation boolean value has unsupported type")),
            };
            return Ok((converted, target_ty));
        }
        match (target.kind, actual.0) {
            (InterfaceScalarKind::Float, InterfaceScalarKind::Float) => {
                if actual.1 == target.width {
                    Ok((value, target_ty))
                } else if actual.1 > target.width {
                    Ok((code.cast(7, target_ty, value), target_ty))
                } else {
                    Ok((code.cast(8, target_ty, value), target_ty))
                }
            }
            (InterfaceScalarKind::BFloat16, InterfaceScalarKind::BFloat16) => {
                if actual.1 == target.width {
                    Ok((value, target_ty))
                } else {
                    Err(metal(
                        "instrumentation bfloat value does not match its metadata",
                    ))
                }
            }
            (InterfaceScalarKind::BFloat16, InterfaceScalarKind::Float) => {
                let float = if actual.1 == 32 {
                    value
                } else if actual.1 > 32 {
                    code.cast(7, self.types.f32, value)
                } else {
                    code.cast(8, self.types.f32, value)
                };
                Ok((code.cast(7, target_ty, float), target_ty))
            }
            (InterfaceScalarKind::Float, InterfaceScalarKind::BFloat16) => {
                let wide = code.cast(8, self.types.f32, value);
                if target.width == 32 {
                    Ok((wide, target_ty))
                } else if target.width > 32 {
                    Ok((code.cast(8, target_ty, wide), target_ty))
                } else {
                    Ok((code.cast(7, target_ty, wide), target_ty))
                }
            }
            (
                InterfaceScalarKind::SignedInt | InterfaceScalarKind::UnsignedInt,
                InterfaceScalarKind::Bool
                | InterfaceScalarKind::SignedInt
                | InterfaceScalarKind::UnsignedInt,
            ) => {
                let width = actual.1;
                if width == target.width {
                    Ok((value, target_ty))
                } else if width > target.width {
                    Ok((code.cast(0, target_ty, value), target_ty))
                } else if target.kind == InterfaceScalarKind::SignedInt {
                    Ok((code.cast(2, target_ty, value), target_ty))
                } else {
                    Ok((code.cast(1, target_ty, value), target_ty))
                }
            }
            _ => Err(metal(
                "instrumentation output value type does not match its metadata",
            )),
        }
    }

    pub fn write_scalar(
        &mut self,
        code: &mut Code,
        byte_offset: u32,
        value: u32,
        value_ty: u32,
        scalar: ScalarType,
    ) -> Result<()> {
        if matches!(
            scalar.kind,
            InterfaceScalarKind::Float8E4M3
                | InterfaceScalarKind::Float8E5M2
                | InterfaceScalarKind::Float6E2M3
                | InterfaceScalarKind::Float6E3M2
                | InterfaceScalarKind::Float4E2M1
                | InterfaceScalarKind::Float8E8M0
                | InterfaceScalarKind::MxInt8
        ) && let Some(Type::Integer(width)) = self.module.types.get(value_ty as usize)
            && *width == scalar.width.max(8)
        {
            self.store_typed(code, byte_offset, value, value_ty, scalar.size())?;
            return Ok(());
        }
        let (converted, _) = self.convert_to(code, value, value_ty, scalar)?;
        let target = scalar_llvm_type(self.module, scalar);
        self.store_typed(code, byte_offset, converted, target, scalar.size())?;
        Ok(())
    }

    fn store_raw(
        &mut self,
        code: &mut Code,
        byte_offset: u32,
        value: u32,
        value_ty: u32,
        size: u32,
        align: u32,
    ) -> Result<()> {
        let ptr_ty = pointer_type(self.module, value_ty, 1);
        let byte_ptr = self.byte_pointer(code, byte_offset);
        let pointer = code.cast(11, ptr_ty, byte_ptr);
        let align_code = match align.max(1).next_power_of_two() {
            1 => 1,
            2 => 2,
            4 => 3,
            _ => 4,
        };
        let _ = size;
        code.store_aligned(value, pointer, align_code);
        Ok(())
    }

    pub fn write_layout_value(
        &mut self,
        code: &mut Code,
        base_offset: u32,
        value: u32,
        value_ty: u32,
        layout: &crate::layout::LayoutType,
        components: u32,
    ) -> Result<()> {
        use crate::layout::LayoutType;
        let (inner, padded_size, padded_align) = match layout {
            LayoutType::Padded { inner, size, align } => {
                (inner.as_ref(), Some(*size), Some(*align))
            }
            other => (other, None, None),
        };
        match inner {
            LayoutType::Scalar(scalar) if components == 1 => {
                self.write_scalar(code, base_offset, value, value_ty, *scalar)
            }
            LayoutType::Vector { scalar, count } if components == *count => {
                let vector_matches = matches!(
                    self.module.types.get(value_ty as usize),
                    Some(Type::Vector { count: value_count, .. }) if *value_count == u64::from(*count)
                );
                let array_element = match self.module.types.get(value_ty as usize) {
                    Some(Type::Array {
                        count: value_count,
                        element,
                    }) if *value_count == u64::from(*count) && scalar.width % 8 == 0 => {
                        Some(*element)
                    }
                    _ => None,
                };
                if vector_matches || *count == 1 {
                    self.write_components(code, base_offset, value, value_ty, *scalar, *count)
                } else if let Some(element_ty) = array_element {
                    for component in 0..*count {
                        let element =
                            code.extract_value(value, &[u64::from(component)], element_ty);
                        let offset = if component == 0 {
                            base_offset
                        } else {
                            binop_add(
                                self.module,
                                code,
                                self.types.i32,
                                base_offset,
                                i64::from(component * scalar.size()),
                            )?
                        };
                        self.write_scalar(code, offset, element, element_ty, *scalar)?;
                    }
                    Ok(())
                } else if let (Some(size), Some(align)) = (padded_size, padded_align) {
                    let (llvm_size, _) = llvm_size_align(self.module, value_ty, 0)?;
                    if llvm_size != size {
                        return Err(metal(
                            "instrumentation value does not match its declared packed layout",
                        ));
                    }
                    self.store_raw(code, base_offset, value, value_ty, size, align)
                } else {
                    Err(metal(
                        "instrumentation value does not match its declared vector width",
                    ))
                }
            }
            _ => Err(metal("instrumentation layout is not a scalar or vector")),
        }
    }

    pub fn write_components(
        &mut self,
        code: &mut Code,
        base_offset: u32,
        value: u32,
        value_ty: u32,
        scalar: ScalarType,
        components: u32,
    ) -> Result<()> {
        let llvm = match self.module.types.get(value_ty as usize) {
            Some(Type::Vector { element, count, .. }) if *count as u32 == components => *element,
            Some(_) if components == 1 => value_ty,
            _ => {
                return Err(metal(
                    "instrumentation output value does not match its declared vector width",
                ));
            }
        };
        for component in 0..components {
            let offset = if component == 0 {
                base_offset
            } else {
                binop_add(
                    self.module,
                    code,
                    self.types.i32,
                    base_offset,
                    i64::from(component * scalar.size()),
                )?
            };
            let element = if components == 1 {
                value
            } else {
                extract_element(self.module, code, value, component, llvm)?
            };
            self.write_scalar(code, offset, element, llvm, scalar)?;
        }
        Ok(())
    }

    pub fn write_word_components(
        &mut self,
        code: &mut Code,
        base_offset: u32,
        value: u32,
        value_ty: u32,
        scalar: ScalarType,
        components: u32,
    ) -> Result<()> {
        let llvm = match self.module.types.get(value_ty as usize) {
            Some(Type::Vector { element, count, .. }) if *count as u32 == components => *element,
            Some(_) if components == 1 => value_ty,
            _ => {
                return Err(metal(
                    "instrumentation output value does not match its declared vector width",
                ));
            }
        };
        let stride = if scalar.width > 32 { 8 } else { 4 };
        for component in 0..components {
            let offset = if component == 0 {
                base_offset
            } else {
                binop_add(
                    self.module,
                    code,
                    self.types.i32,
                    base_offset,
                    i64::from(component * stride),
                )?
            };
            let element = if components == 1 {
                value
            } else {
                extract_element(self.module, code, value, component, llvm)?
            };
            match self.module.types.get(llvm as usize).cloned() {
                Some(Type::Integer(1)) => {
                    let word = code.cast(1, self.types.i32, element);
                    self.store_typed(code, offset, word, self.types.i32, 4)?;
                }
                Some(Type::Integer(8 | 16)) => {
                    let word = code.cast(1, self.types.i32, element);
                    self.store_typed(code, offset, word, self.types.i32, 4)?;
                }
                Some(Type::Integer(32)) => {
                    self.store_typed(code, offset, element, self.types.i32, 4)?;
                }
                Some(Type::Integer(64)) => {
                    let low = code.cast(0, self.types.i32, element);
                    let shift = i64_id(self.module, 32)?;
                    let high = code.binop(BinopKind::Lshr, self.types.i64, element, shift);
                    let high = code.cast(0, self.types.i32, high);
                    self.store_typed(code, offset, low, self.types.i32, 4)?;
                    let second = binop_add(self.module, code, self.types.i32, offset, 4)?;
                    self.store_typed(code, second, high, self.types.i32, 4)?;
                }
                Some(Type::Half) => {
                    let bits = code.cast(11, self.types.i16, element);
                    let word = code.cast(1, self.types.i32, bits);
                    self.store_typed(code, offset, word, self.types.i32, 4)?;
                }
                Some(Type::BFloat) => {
                    let bits = code.cast(11, self.types.i16, element);
                    let word = code.cast(1, self.types.i32, bits);
                    self.store_typed(code, offset, word, self.types.i32, 4)?;
                }
                Some(Type::Float) => {
                    let word = code.cast(11, self.types.i32, element);
                    self.store_typed(code, offset, word, self.types.i32, 4)?;
                }
                Some(Type::Double) => {
                    let bits = code.cast(11, self.types.i64, element);
                    let low = code.cast(0, self.types.i32, bits);
                    let shift = i64_id(self.module, 32)?;
                    let high = code.binop(BinopKind::Lshr, self.types.i64, bits, shift);
                    let high = code.cast(0, self.types.i32, high);
                    self.store_typed(code, offset, low, self.types.i32, 4)?;
                    let second = binop_add(self.module, code, self.types.i32, offset, 4)?;
                    self.store_typed(code, second, high, self.types.i32, 4)?;
                }
                _ => return Err(metal("instrumentation word value has unsupported type")),
            }
        }
        Ok(())
    }

    fn integer_constant(&self, ty: u32, width: u32, value: i64) -> Result<u32> {
        constant_id(self.module, ty, &Constant::Integer { value, width })
    }

    fn store_component_word(
        &mut self,
        code: &mut Code,
        offset: u32,
        value: u32,
        value_ty: u32,
    ) -> Result<()> {
        match self.module.types.get(value_ty as usize).cloned() {
            Some(Type::Integer(1 | 8 | 16)) => {
                let word = if value_ty == self.types.i32 {
                    value
                } else {
                    code.cast(1, self.types.i32, value)
                };
                self.store_typed(code, offset, word, self.types.i32, 4)
            }
            Some(Type::Integer(32)) => self.store_typed(code, offset, value, self.types.i32, 4),
            Some(Type::Integer(width)) => {
                let low = code.cast(0, self.types.i32, value);
                self.store_typed(code, offset, low, self.types.i32, 4)?;
                let _ = width;
                Ok(())
            }
            Some(Type::Half) => {
                let bits = code.cast(11, self.types.i16, value);
                let word = code.cast(1, self.types.i32, bits);
                self.store_typed(code, offset, word, self.types.i32, 4)
            }
            Some(Type::BFloat) => {
                let bits = code.cast(11, self.types.i16, value);
                let word = code.cast(1, self.types.i32, bits);
                self.store_typed(code, offset, word, self.types.i32, 4)
            }
            Some(Type::Float) => {
                let word = code.cast(11, self.types.i32, value);
                self.store_typed(code, offset, word, self.types.i32, 4)
            }
            Some(Type::Double) => {
                let bits = code.cast(11, self.types.i64, value);
                let low = code.cast(0, self.types.i32, bits);
                let shift = i64_id(self.module, 32)?;
                let high = code.binop(BinopKind::Lshr, self.types.i64, bits, shift);
                let high = code.cast(0, self.types.i32, high);
                self.store_typed(code, offset, low, self.types.i32, 4)?;
                let second = binop_add(self.module, code, self.types.i32, offset, 4)?;
                self.store_typed(code, second, high, self.types.i32, 4)
            }
            _ => Err(metal("instrumentation word value has unsupported type")),
        }
    }

    pub fn write_layout_words(
        &mut self,
        code: &mut Code,
        base_offset: u32,
        value: u32,
        value_ty: u32,
        layout: &crate::layout::LayoutType,
        components: u32,
    ) -> Result<()> {
        use crate::layout::LayoutType;
        let inner = match layout {
            LayoutType::Padded { inner, .. } => inner.as_ref(),
            other => other,
        };
        match inner {
            LayoutType::Scalar(scalar) if components == 1 => {
                if matches!(
                    scalar.kind,
                    InterfaceScalarKind::Float8E4M3
                        | InterfaceScalarKind::Float8E5M2
                        | InterfaceScalarKind::Float6E2M3
                        | InterfaceScalarKind::Float6E3M2
                        | InterfaceScalarKind::Float4E2M1
                        | InterfaceScalarKind::Float8E8M0
                        | InterfaceScalarKind::MxInt8
                ) {
                    let mut word = value;
                    if let Some(Type::Integer(width)) =
                        self.module.types.get(value_ty as usize).cloned()
                        && width > 32
                    {
                        word = code.cast(0, self.types.i32, value);
                    } else if let Some(Type::Integer(width)) =
                        self.module.types.get(value_ty as usize).cloned()
                        && width < 8
                    {
                        let mask = self.integer_constant(value_ty, width, (1i64 << width) - 1)?;
                        word = code.binop(BinopKind::And, value_ty, value, mask);
                    }
                    self.store_component_word(code, base_offset, word, value_ty)
                } else {
                    self.write_word_components(code, base_offset, value, value_ty, *scalar, 1)
                }
            }
            LayoutType::Vector { scalar, count } if components == *count => {
                let matches_vector = matches!(
                    self.module.types.get(value_ty as usize),
                    Some(Type::Vector { count: value_count, .. }) if *value_count == u64::from(*count)
                );
                if matches_vector {
                    return self.write_word_components(
                        code,
                        base_offset,
                        value,
                        value_ty,
                        *scalar,
                        *count,
                    );
                }
                if let Some((count_value, element_ty)) =
                    match self.module.types.get(value_ty as usize) {
                        Some(Type::Array {
                            count: value_count,
                            element,
                        }) if *value_count == u64::from(*count) && scalar.width % 8 == 0 => {
                            Some((*value_count, *element))
                        }
                        _ => None,
                    }
                {
                    let _ = count_value;
                    for component in 0..*count {
                        let element =
                            code.extract_value(value, &[u64::from(component)], element_ty);
                        let offset = if component == 0 {
                            base_offset
                        } else {
                            binop_add(
                                self.module,
                                code,
                                self.types.i32,
                                base_offset,
                                i64::from(component * 4),
                            )?
                        };
                        if matches!(
                            scalar.kind,
                            InterfaceScalarKind::Float8E4M3
                                | InterfaceScalarKind::Float8E5M2
                                | InterfaceScalarKind::Float6E2M3
                                | InterfaceScalarKind::Float6E3M2
                                | InterfaceScalarKind::Float4E2M1
                                | InterfaceScalarKind::Float8E8M0
                                | InterfaceScalarKind::MxInt8
                        ) {
                            let word = code.cast(1, self.types.i32, element);
                            self.store_typed(code, offset, word, self.types.i32, 4)?;
                        } else {
                            self.write_word_components(
                                code, offset, element, element_ty, *scalar, 1,
                            )?;
                        }
                    }
                    return Ok(());
                }
                if let Some(Type::Integer(width)) =
                    self.module.types.get(value_ty as usize).cloned()
                    && width <= 64
                    && width >= scalar.width
                {
                    let mask_value = if scalar.width >= 32 {
                        i64::from(u32::MAX)
                    } else {
                        (1i64 << scalar.width) - 1
                    };
                    let mask = self.integer_constant(value_ty, width, mask_value)?;
                    for component in 0..*count {
                        let shift_bits = i64::from(component * scalar.width);
                        let shifted = if shift_bits == 0 {
                            value
                        } else {
                            let shift = self.integer_constant(value_ty, width, shift_bits)?;
                            code.binop(BinopKind::Lshr, value_ty, value, shift)
                        };
                        let extracted = code.binop(BinopKind::And, value_ty, shifted, mask);
                        let word = if width > 32 {
                            code.cast(0, self.types.i32, extracted)
                        } else if width == 32 {
                            extracted
                        } else {
                            code.cast(1, self.types.i32, extracted)
                        };
                        let offset = if component == 0 {
                            base_offset
                        } else {
                            binop_add(
                                self.module,
                                code,
                                self.types.i32,
                                base_offset,
                                i64::from(component * 4),
                            )?
                        };
                        self.store_typed(code, offset, word, self.types.i32, 4)?;
                    }
                    Ok(())
                } else {
                    self.write_word_components(code, base_offset, value, value_ty, *scalar, *count)
                }
            }
            _ => Err(metal("instrumentation layout is not a scalar or vector")),
        }
    }

    pub fn store_i32(&mut self, code: &mut Code, byte_offset: u32, value: u32) -> Result<()> {
        self.store_typed(code, byte_offset, value, self.types.i32, 4)
    }
}

pub fn write_message_payload(
    writer: &mut BufferWriter<'_>,
    code: &mut Code,
    base_offset: u32,
    first_word: u32,
    values: &[(u32, u32)],
    specs: &[MessageFormatArgument],
) -> Result<()> {
    let mut word = first_word;
    for ((value, value_ty), spec) in values.iter().zip(specs.iter()) {
        let argument = spec.argument;
        let components = argument.components;
        let llvm = match writer.module.types.get(*value_ty as usize) {
            Some(Type::Vector { element, count, .. }) if *count as u32 == components => *element,
            Some(_) if components == 1 => *value_ty,
            _ => {
                return Err(metal(
                    "os_log argument does not match the format specifier width",
                ));
            }
        };
        for component in 0..components {
            let element = if components == 1 {
                *value
            } else {
                extract_element(writer.module, code, *value, component, llvm)?
            };
            let mut words = Vec::new();
            match argument.kind {
                ScalarKind::Bool => {
                    let word = match writer.module.types.get(llvm as usize) {
                        Some(Type::Integer(1)) => code.cast(1, writer.types.i32, element),
                        Some(Type::Integer(8 | 16 | 32)) => code.cast(1, writer.types.i32, element),
                        _ => return Err(metal("os_log boolean argument has unsupported type")),
                    };
                    words.push(word);
                }
                ScalarKind::Int16 | ScalarKind::Int32 | ScalarKind::Uint16 | ScalarKind::Uint32 => {
                    let target = if matches!(argument.kind, ScalarKind::Int16 | ScalarKind::Int32) {
                        InterfaceScalarKind::SignedInt
                    } else {
                        InterfaceScalarKind::UnsignedInt
                    };
                    let input = match writer.module.types.get(llvm as usize) {
                        Some(Type::Integer(1)) => code.cast(1, writer.types.i32, element),
                        Some(Type::Integer(8 | 16)) => {
                            if target == InterfaceScalarKind::SignedInt {
                                code.cast(2, writer.types.i32, element)
                            } else {
                                code.cast(1, writer.types.i32, element)
                            }
                        }
                        Some(Type::Integer(32)) => element,
                        _ => return Err(metal("os_log integer argument has unsupported type")),
                    };
                    let size = spec.size.max(1);
                    let masked = if size == 4 {
                        input
                    } else {
                        let bits = i64_id(writer.module, i64::from(size * 8))?;
                        if target == InterfaceScalarKind::SignedInt {
                            let left = code.binop(BinopKind::Shl, writer.types.i32, input, bits);
                            code.binop(BinopKind::Ashr, writer.types.i32, left, bits)
                        } else {
                            let shift = i64_id(writer.module, i64::from((4 - size) * 8))?;
                            let left = code.binop(BinopKind::Shl, writer.types.i32, input, shift);
                            code.binop(BinopKind::Lshr, writer.types.i32, left, shift)
                        }
                    };
                    words.push(masked);
                }
                ScalarKind::Int64 | ScalarKind::Uint64 => {
                    let wide = match writer.module.types.get(llvm as usize) {
                        Some(Type::Integer(64)) => element,
                        Some(Type::Integer(32)) => {
                            let opcode = if argument.kind == ScalarKind::Int64 {
                                2
                            } else {
                                1
                            };
                            code.cast(opcode, writer.types.i64, element)
                        }
                        _ => return Err(metal("os_log 64-bit argument has unsupported type")),
                    };
                    let low = code.cast(0, writer.types.i32, wide);
                    let shift = i64_id(writer.module, 32)?;
                    let high = code.binop(BinopKind::Lshr, writer.types.i64, wide, shift);
                    let high = code.cast(0, writer.types.i32, high);
                    words.extend([low, high]);
                }
                ScalarKind::Float16
                | ScalarKind::Float32
                | ScalarKind::BFloat16
                | ScalarKind::Float8E4M3
                | ScalarKind::Float8E5M2
                | ScalarKind::Float6E2M3
                | ScalarKind::Float6E3M2
                | ScalarKind::Float4E2M1
                | ScalarKind::Float8E8M0
                | ScalarKind::MxInt8 => {
                    let float = match writer.module.types.get(llvm as usize) {
                        Some(Type::Float) => element,
                        Some(Type::Double) => code.cast(7, writer.types.f32, element),
                        Some(Type::Half | Type::BFloat) => code.cast(8, writer.types.f32, element),
                        Some(Type::Integer(8)) => code.cast(1, writer.types.i32, element),
                        _ => return Err(metal("os_log float argument has unsupported type")),
                    };
                    let bits = code.cast(11, writer.types.i32, float);
                    words.push(bits);
                }
                ScalarKind::Float64 => {
                    let double = match writer.module.types.get(llvm as usize) {
                        Some(Type::Double) => element,
                        Some(Type::Float) => code.cast(8, writer.types.f64, element),
                        Some(Type::Half) => code.cast(8, writer.types.f64, element),
                        _ => return Err(metal("os_log double argument has unsupported type")),
                    };
                    let bits = code.cast(11, writer.types.i64, double);
                    let low = code.cast(0, writer.types.i32, bits);
                    let shift = i64_id(writer.module, 32)?;
                    let high = code.binop(BinopKind::Lshr, writer.types.i64, bits, shift);
                    let high = code.cast(0, writer.types.i32, high);
                    words.extend([low, high]);
                }
            }
            for item in words {
                let offset = binop_add(
                    writer.module,
                    code,
                    writer.types.i32,
                    base_offset,
                    i64::from(word * 4),
                )?;
                writer.store_i32(code, offset, item)?;
                word += 1;
                if word >= crate::message::RECORD_WORDS {
                    return Err(metal("os_log payload exceeds the record size"));
                }
            }
        }
    }
    Ok(())
}

pub fn invocation_words(
    module: &Module,
    code: &mut Code,
    types: &Types,
    stage: TraceStage,
    builtins: &[Option<u32>],
    builtin_types: &[u32],
) -> Result<[u32; 4]> {
    let zero = i32_id(module, 0)?;
    let extract = |code: &mut Code, value: u32, vector_ty: u32, component: u32| -> Result<u32> {
        let element = match module.types.get(vector_ty as usize) {
            Some(Type::Vector { element, .. }) => *element,
            _ => vector_ty,
        };
        let index = i32_id(module, i64::from(component))?;
        Ok(code.extract_element(value, index, element))
    };
    let words = match stage {
        TraceStage::Vertex => {
            let vertex =
                builtins[0].ok_or_else(|| metal("vertex invocation builtin is missing"))?;
            let instance =
                builtins[1].ok_or_else(|| metal("instance invocation builtin is missing"))?;
            [vertex, instance, zero, zero]
        }
        TraceStage::Fragment => {
            let position =
                builtins[0].ok_or_else(|| metal("fragment position builtin is missing"))?;
            let ty = builtin_types[0];
            let x = extract(code, position, ty, 0)?;
            let y = extract(code, position, ty, 1)?;
            let x = code.cast(11, types.i32, x);
            let y = code.cast(11, types.i32, y);
            [x, y, zero, zero]
        }
        TraceStage::Tile => {
            let position = builtins[0].ok_or_else(|| metal("tile position builtin is missing"))?;
            let ty = builtin_types[0];
            let x = extract(code, position, ty, 0)?;
            let y = extract(code, position, ty, 1)?;
            [x, y, zero, zero]
        }
        TraceStage::Compute | TraceStage::Object | TraceStage::Mesh => {
            let grid = builtins[0].ok_or_else(|| metal("grid position builtin is missing"))?;
            let ty = builtin_types[0];
            let x = extract(code, grid, ty, 0)?;
            let y = extract(code, grid, ty, 1)?;
            let z = extract(code, grid, ty, 2)?;
            [x, y, z, zero]
        }
        _ => return Err(metal("unsupported message stage")),
    };
    Ok(words)
}
