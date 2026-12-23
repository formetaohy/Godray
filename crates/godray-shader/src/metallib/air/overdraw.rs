use crate::error::Result;
use crate::trace::TraceStage;

use super::build::{BodyEditor, Code};
use super::emit::{self, AddedArgument, extract_element, i32_id, metal};
use super::interface;
use super::ir::*;

pub struct Instrumented {
    pub bitcode: Vec<u8>,
    pub buffer_index: u32,
}

pub fn instrument_overdraw_log(
    bitcode: &[u8],
    function: &str,
    reserved_buffers: &[u32],
    width: u32,
    height: u32,
    capacity: u32,
    tag: u32,
) -> Result<Instrumented> {
    crate::overdraw::buffer_bytes(width, height)?;
    crate::overdraw::log_buffer_bytes(capacity)?;
    let mut module = super::decode(bitcode)?;
    let parsed = interface::parse(&module);
    let entry = parsed
        .entry(function, Some(TraceStage::Fragment.shader_stage()))
        .or_else(|| parsed.by_name(function))
        .cloned()
        .ok_or_else(|| {
            metal(format!(
                "Metal library has no entry metadata for function {function}"
            ))
        })?;
    let global_index = entry.global_index;
    let types = emit::prepare_types(&mut module);
    let old_count = emit::old_param_count(&module, global_index)?;
    let buffer_index = emit::choose_buffer_index(&entry, reserved_buffers)?;
    let existing_position = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.position")
        .map(|argument| argument.param_index);
    let existing_position_ty = match existing_position {
        Some(param_index) => match module
            .types
            .get(module.globals[global_index].type_id as usize)
        {
            Some(Type::Function { params, .. }) => Some(
                params
                    .get(param_index as usize)
                    .copied()
                    .ok_or_else(|| metal("Metal pixel shader position parameter is missing"))?,
            ),
            _ => return Err(metal("function type is missing")),
        },
        None => None,
    };
    let float4 = module.ensure_type(Type::Vector {
        count: 4,
        element: types.f32,
        scalable: false,
    });
    let position_ty = existing_position_ty.unwrap_or(float4);
    if !matches!(
        module.types.get(position_ty as usize),
        Some(Type::Vector {
            count: 4,
            element,
            ..
        }) if *element == types.f32
    ) {
        return Err(metal(
            "Metal pixel shader position input is not a float4 vector",
        ));
    }
    let constants = [
        i64::from(width),
        i64::from(height),
        i64::from(capacity),
        i64::from(capacity.saturating_sub(1)),
        i64::from(tag),
        (crate::overdraw::LOG_HEADER_BYTES / 4) as i64,
        (crate::overdraw::LOG_RECORD_BYTES / 4) as i64,
    ];
    emit::ensure_common_constants(&mut module, &constants)?;
    let (callee, atomic_ty) = emit::declare_atomic_add(&mut module, &types)?;
    let i32_ptr = module.ensure_type(Type::TypedPointer {
        pointee: types.i32,
        address_space: 1,
    });
    let mut params = vec![types.ptr1_i8];
    let mut metadata = vec![AddedArgument::Buffer {
        location: buffer_index,
        type_name: "uint",
        arg_name: "__godray_overdraw_buffer",
    }];
    if existing_position.is_none() {
        params.push(float4);
        metadata.push(AddedArgument::Builtin {
            kind: "air.position",
            type_name: "float4",
            arg_name: "__godray_overdraw_fragment",
        });
    }
    let added = emit::append_arguments(
        &mut module,
        function,
        global_index,
        old_count,
        &params,
        &metadata,
    )?;
    let buffer_arg = added[0];
    let module_count = module.module_value_count();
    let position_value = match existing_position {
        Some(param_index) => module_count + param_index,
        None => added[1],
    };
    let mut code = Code::new();
    let x_float = extract_element(&module, &mut code, position_value, 0, types.f32)?;
    let y_float = extract_element(&module, &mut code, position_value, 1, types.f32)?;
    let x = code.cast(3, types.i32, x_float);
    let y = code.cast(3, types.i32, y_float);
    let width_id = i32_id(&module, i64::from(width))?;
    let height_id = i32_id(&module, i64::from(height))?;
    let mx = code.binop(BinopKind::Urem, types.i32, x, width_id);
    let my = code.binop(BinopKind::Urem, types.i32, y, height_id);
    let row = code.binop(BinopKind::Mul, types.i32, my, width_id);
    let index = code.binop(BinopKind::Add, types.i32, row, mx);
    let base = code.cast(11, i32_ptr, buffer_arg);
    let one = i32_id(&module, 1)?;
    let zero = i32_id(&module, 0)?;
    let two = i32_id(&module, 2)?;
    let true_i1 = emit::bool_id(&module, true)?;
    let capacity_id = i32_id(&module, i64::from(capacity))?;
    let last_id = i32_id(&module, i64::from(capacity.saturating_sub(1)))?;
    let tag_id = i32_id(&module, i64::from(tag))?;
    let header_words = i32_id(&module, (crate::overdraw::LOG_HEADER_BYTES / 4) as i64)?;
    let record_words = i32_id(&module, (crate::overdraw::LOG_RECORD_BYTES / 4) as i64)?;
    let counter = code.gep(types.i32, i32_ptr, base, &[zero]);
    let slot = code.call(
        atomic_ty,
        callee,
        vec![counter, one, zero, two, true_i1],
        Some(types.i32),
    );
    let fits = code.cmp(36, types.i32, slot, capacity_id, types.i1, false);
    let selected = code.select(fits, slot, last_id, types.i32);
    let record_offset = code.binop(BinopKind::Mul, types.i32, selected, record_words);
    let pixel_offset = code.binop(BinopKind::Add, types.i32, record_offset, header_words);
    let pixel_pointer = code.gep(types.i32, i32_ptr, base, &[pixel_offset]);
    code.store(index, pixel_pointer);
    let tag_offset = code.binop(BinopKind::Add, types.i32, pixel_offset, one);
    let tag_pointer = code.gep(types.i32, i32_ptr, base, &[tag_offset]);
    code.store(tag_id, tag_pointer);
    let insert_at = module
        .function_body(global_index)
        .ok_or_else(|| metal("Metal function body is missing"))?
        .instructions
        .iter()
        .position(|instruction| !matches!(instruction, Instruction::Phi { .. }))
        .unwrap_or(0);
    let mut editor = BodyEditor::new(&mut module, global_index)?;
    editor.insert(insert_at, code)?;
    let encoded = super::encode(editor.module)?;
    Ok(Instrumented {
        bitcode: encoded,
        buffer_index,
    })
}
