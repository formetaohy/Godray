use std::collections::BTreeMap;

use crate::error::Result;
use crate::interface::{MeshBuiltIn, Topology};
use crate::layout::LayoutType;
use crate::meshout::{
    LeafKind, MESH_COUNTS_OFFSET, MESH_HEADER_BYTES, MeshOutput, OutputLeaf, OutputSlot,
    TASK_COUNTS_OFFSET, TASK_PAYLOAD_OFFSET, TaskOutput,
};
use crate::metallib::air::interface::MeshInfo;
use crate::trace::TraceStage;

use super::build::{BodyEditor, Code};
use super::emit::{
    AddedArgument, BufferWriter, append_arguments, binop_add, binop_mul, choose_buffer_index,
    ensure_common_constants, extract_element, i32_id, metal, old_param_count, prepare_types,
    resolve_inserted, validate_stage,
};
use super::interface;
use super::ir::*;

pub struct MeshOutputInstrumented {
    pub bitcode: Vec<u8>,
    pub output: MeshOutput,
    pub buffer_index: u32,
}

pub struct ObjectOutputInstrumented {
    pub bitcode: Vec<u8>,
    pub output: TaskOutput,
    pub buffer_index: u32,
}

fn align16(value: u32) -> Result<u32> {
    value
        .div_ceil(16)
        .checked_mul(16)
        .ok_or(crate::error::Error::LayoutOverflow)
}

fn leaf_layout(type_name: &str) -> Result<LayoutType> {
    crate::msl::parse_layout_text(type_name).ok_or_else(|| {
        metal(format!(
            "mesh output type {type_name} is not a scalar or vector"
        ))
    })
}

fn leaf_kind(type_name: &str) -> Result<(crate::interface::ScalarType, u32)> {
    fn walk(layout: &LayoutType) -> Option<(crate::interface::ScalarType, u32)> {
        match layout {
            LayoutType::Padded { inner, .. } => walk(inner),
            LayoutType::Scalar(scalar) => Some((*scalar, 1)),
            LayoutType::Vector { scalar, count } => Some((*scalar, *count)),
            _ => None,
        }
    }
    walk(&leaf_layout(type_name)?)
        .ok_or_else(|| metal(format!("mesh output type {type_name} is not mirrorable")))
}

fn built_in_of(kind: &str) -> Option<MeshBuiltIn> {
    Some(match kind {
        "air.position" => MeshBuiltIn::Position,
        "air.point_size" => MeshBuiltIn::PointSize,
        "air.clip_distance" => MeshBuiltIn::ClipDistance,
        "air.render_target_array_index" => MeshBuiltIn::Layer,
        "air.viewport_array_index" => MeshBuiltIn::ViewportIndex,
        "air.primitive_id" => MeshBuiltIn::PrimitiveId,
        _ => return None,
    })
}

struct SlotField {
    descriptor_kind: String,
    data_index: Option<u32>,
    name: String,
    scalar: crate::interface::ScalarType,
    components: u32,
    layout: LayoutType,
    built_in: Option<MeshBuiltIn>,
}

fn descriptor_field(
    descriptor: &interface::OutputDescriptor,
    default_name: &str,
) -> Result<SlotField> {
    let type_name =
        descriptor
            .type_name
            .clone()
            .unwrap_or_else(|| match descriptor.kind.as_str() {
                "air.position" => "float4".to_owned(),
                "air.point_size" => "float".to_owned(),
                "air.clip_distance" => "float".to_owned(),
                _ => String::new(),
            });
    let layout = leaf_layout(&type_name)?;
    let (scalar, mut components) = leaf_kind(&type_name)?;
    if descriptor.kind == "air.clip_distance" {
        let size = descriptor.clip_distance_array_size.unwrap_or(1);
        if size == 0 {
            return Err(metal("mesh clip distance output has zero array size"));
        }
        components = size;
    }
    Ok(SlotField {
        descriptor_kind: descriptor.kind.clone(),
        data_index: descriptor.data_index,
        name: descriptor
            .name
            .clone()
            .unwrap_or_else(|| default_name.to_owned()),
        scalar,
        components,
        layout,
        built_in: built_in_of(&descriptor.kind),
    })
}

fn assign_slots(
    fields: &[SlotField],
    cursor: &mut u32,
    array_length: u32,
    start_variable: u32,
) -> Result<Vec<OutputSlot>> {
    let mut slots = Vec::new();
    for (slot_index, field) in fields.iter().enumerate() {
        let bytes = field
            .scalar
            .size()
            .checked_mul(field.components)
            .ok_or(crate::error::Error::LayoutOverflow)?;
        let stride = align16(bytes)?.max(16);
        let offset = align16(*cursor)?;
        *cursor = offset
            .checked_add(
                stride
                    .checked_mul(array_length)
                    .ok_or(crate::error::Error::LayoutOverflow)?,
            )
            .ok_or(crate::error::Error::LayoutOverflow)?;
        let kind = if field.components == 1 {
            LeafKind::Scalar(field.scalar)
        } else {
            LeafKind::Vector {
                scalar: field.scalar,
                count: field.components,
            }
        };
        slots.push(OutputSlot {
            variable: start_variable + slot_index as u32,
            name: field.name.clone(),
            location: None,
            component: None,
            built_in: field.built_in,
            flat: false,
            offset,
            stride,
            array_length,
            leaf: vec![OutputLeaf {
                path: Vec::new(),
                offset: 0,
                kind,
                member_built_in: None,
            }],
        });
    }
    Ok(slots)
}

fn topology_of(info: &MeshInfo) -> Result<Topology> {
    let name = info
        .topology
        .as_deref()
        .ok_or_else(|| metal("mesh type metadata has no topology"))?;
    let name = name.strip_prefix("air.").unwrap_or(name);
    match name {
        "triangle" => Ok(Topology::Triangle),
        "line" => Ok(Topology::Line),
        "point" => Ok(Topology::Point),
        other => Err(metal(format!("mesh topology {other} is not supported"))),
    }
}

fn mesh_layout(info: &MeshInfo) -> Result<(MeshOutput, Vec<SlotField>, Vec<SlotField>)> {
    if info.max_vertices == 0 || info.max_primitives == 0 {
        return Err(metal("mesh type metadata has zero vertices or primitives"));
    }
    if info.max_vertices > 1024 || info.max_primitives > 1024 {
        return Err(metal("mesh type metadata exceeds supported bounds"));
    }
    let topology = topology_of(info)?;
    let indices_per_primitive = topology.indices_per_primitive();
    let mut vertex_fields = Vec::new();
    for (index, descriptor) in info.vertex_outputs.iter().enumerate() {
        vertex_fields.push(descriptor_field(descriptor, &format!("vertex{index}"))?);
    }
    let mut primitive_fields = Vec::new();
    for (index, descriptor) in info.primitive_outputs.iter().enumerate() {
        primitive_fields.push(descriptor_field(descriptor, &format!("primitive{index}"))?);
    }
    let total_indices = info
        .max_primitives
        .checked_mul(indices_per_primitive)
        .ok_or(crate::error::Error::LayoutOverflow)?;
    let indices_bytes = align16(
        total_indices
            .checked_mul(4)
            .ok_or(crate::error::Error::LayoutOverflow)?,
    )?;
    let mut cursor = MESH_HEADER_BYTES
        .checked_add(indices_bytes)
        .ok_or(crate::error::Error::LayoutOverflow)?;
    let vertex_data_offset = cursor;
    let vertex_slot = assign_slots(&vertex_fields, &mut cursor, info.max_vertices, 0)?;
    let primitive_data_offset = cursor;
    let primitive_slot = assign_slots(
        &primitive_fields,
        &mut cursor,
        info.max_primitives,
        vertex_slot.len() as u32,
    )?;
    let meshlet_stride = align16(cursor)?;
    let index_stride = align16(
        indices_per_primitive
            .checked_mul(4)
            .ok_or(crate::error::Error::LayoutOverflow)?,
    )?;
    let index_leaf = vec![OutputLeaf {
        path: Vec::new(),
        offset: 0,
        kind: LeafKind::Vector {
            scalar: crate::interface::ScalarType {
                kind: crate::interface::ScalarKind::UnsignedInt,
                width: 32,
            },
            count: indices_per_primitive,
        },
        member_built_in: None,
    }];
    let index_built_in = match topology {
        Topology::Point => MeshBuiltIn::PrimitivePointIndices,
        Topology::Line => MeshBuiltIn::PrimitiveLineIndices,
        Topology::Triangle => MeshBuiltIn::PrimitiveTriangleIndices,
    };
    let index_slot = Some(OutputSlot {
        variable: (vertex_slot.len() + primitive_slot.len()) as u32,
        name: "indices".to_owned(),
        location: None,
        component: None,
        built_in: Some(index_built_in),
        flat: true,
        offset: MESH_HEADER_BYTES,
        stride: index_stride,
        array_length: info.max_primitives,
        leaf: index_leaf,
    });
    Ok((
        MeshOutput {
            meshlet_stride,
            counts_offset: MESH_COUNTS_OFFSET,
            indices_offset: MESH_HEADER_BYTES,
            indices_bytes,
            vertex_data_offset,
            primitive_data_offset,
            indices_per_primitive,
            max_vertices: info.max_vertices,
            max_primitives: info.max_primitives,
            vertex_slot,
            primitive_slot,
            index_slot,
            spec_id: 0,
        },
        vertex_fields,
        primitive_fields,
    ))
}

enum MeshAction {
    Field {
        slot: usize,
        primitive: bool,
        value_arg: usize,
        index_arg: usize,
        array_index_arg: Option<usize>,
        scalar: crate::interface::ScalarType,
        components: u32,
        layout: LayoutType,
    },
    Index {
        index_arg: usize,
        vertex_arg: usize,
    },
    PrimitiveCount {
        count_arg: usize,
    },
}

struct MeshCallPlan {
    instruction: usize,
    action: MeshAction,
}

fn body_integer(module: &Module, body: &FunctionBody, id: u32) -> Option<i64> {
    if let Some(value) = module.integer_value(id) {
        return Some(value);
    }
    if id >= module.module_value_count() {
        let local = body
            .local_constants
            .get((id - module.module_value_count()) as usize)?;
        if let Constant::Integer { value, .. } = &local.constant {
            return Some(*value);
        }
    }
    None
}

fn intrinsic_kind(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    if name == "air.set_position_mesh" {
        return Some(("vertex", Some("air.position")));
    }
    if name == "air.set_point_size_mesh" {
        return Some(("vertex", Some("air.point_size")));
    }
    if name == "air.set_clip_distance_mesh" {
        return Some(("vertex", Some("air.clip_distance")));
    }
    if name == "air.set_render_target_array_index_mesh.i32"
        || name == "air.set_render_target_array_index_mesh"
    {
        return Some(("vertex", Some("air.render_target_array_index")));
    }
    if name == "air.set_viewport_array_index_mesh.i32"
        || name == "air.set_viewport_array_index_mesh"
    {
        return Some(("vertex", Some("air.viewport_array_index")));
    }
    if name == "air.set_primitive_id_mesh" {
        return Some(("primitive", Some("air.primitive_id")));
    }
    if name == "air.set_index_mesh" {
        return Some(("index", None));
    }
    if name == "air.set_primitive_count_mesh" {
        return Some(("count", None));
    }
    if name == "air.set_vertex_data_mesh" || name.starts_with("air.set_vertex_data_mesh.") {
        return Some(("vertex_data", None));
    }
    if name == "air.set_primitive_data_mesh" || name.starts_with("air.set_primitive_data_mesh.") {
        return Some(("primitive_data", None));
    }
    None
}

fn find_slot(fields: &[SlotField], kind: &str, data_index: Option<u32>) -> Option<usize> {
    fields.iter().position(|field| {
        let kind_matches = field.descriptor_kind == kind
            || (kind == "air.render_target_array_index"
                && field.descriptor_kind == "air.mesh_render_target_array_index")
            || (kind == "air.viewport_array_index"
                && field.descriptor_kind == "air.mesh_viewport_array_index");
        kind_matches
            && (data_index.is_none()
                || field.data_index == data_index
                || field.data_index.is_none())
    })
}

fn analyze_mesh(
    module: &Module,
    body: &FunctionBody,
    vertex_fields: &[SlotField],
    primitive_fields: &[SlotField],
) -> Result<Vec<MeshCallPlan>> {
    let mut plans = Vec::new();
    for (instruction_index, instruction) in body.instructions.iter().enumerate() {
        let Instruction::Call { callee, args, .. } = instruction else {
            continue;
        };
        let Some(name) = super::emit::callee_name(module, *callee) else {
            continue;
        };
        let Some((category, kind)) = intrinsic_kind(name) else {
            continue;
        };
        let action = match category {
            "vertex" | "vertex_data" => {
                let kind = if category == "vertex_data" {
                    "air.mesh_vertex_data"
                } else {
                    kind.ok_or_else(|| metal("mesh vertex intrinsic kind is missing"))?
                };
                let (data_index, index_arg, value_arg, array_index_arg) = if category
                    == "vertex_data"
                {
                    let data_index = args
                        .get(1)
                        .copied()
                        .and_then(|id| body_integer(module, body, id))
                        .and_then(|value| u32::try_from(value).ok())
                        .ok_or_else(|| {
                            metal("mesh set_vertex_data intrinsic has a non-constant data index")
                        })?;
                    (Some(data_index), 2usize, 3usize, None)
                } else if kind == "air.clip_distance" {
                    (None, 2usize, 3usize, Some(1usize))
                } else {
                    (None, 1usize, 2usize, None)
                };
                let slot = find_slot(vertex_fields, kind, data_index).ok_or_else(|| {
                    metal(format!(
                        "mesh shader writes {kind} but mesh type metadata does not declare it"
                    ))
                })?;
                if let Some(index_arg) = array_index_arg
                    && let Some(index) = args
                        .get(index_arg)
                        .copied()
                        .and_then(|id| body_integer(module, body, id))
                    && (index < 0 || index >= i64::from(vertex_fields[slot].components))
                {
                    return Err(metal(format!(
                        "mesh clip distance index {index} is outside the declared array size {}",
                        vertex_fields[slot].components
                    )));
                }
                MeshAction::Field {
                    slot,
                    primitive: false,
                    value_arg,
                    index_arg,
                    array_index_arg,
                    scalar: vertex_fields[slot].scalar,
                    components: vertex_fields[slot].components,
                    layout: vertex_fields[slot].layout.clone(),
                }
            }
            "primitive" | "primitive_data" => {
                let kind = if category == "primitive_data" {
                    "air.mesh_primitive_data"
                } else {
                    kind.ok_or_else(|| metal("mesh primitive intrinsic kind is missing"))?
                };
                let (data_index, value_arg) = if category == "primitive_data" {
                    let data_index = args
                        .get(1)
                        .copied()
                        .and_then(|id| body_integer(module, body, id))
                        .and_then(|value| u32::try_from(value).ok())
                        .ok_or_else(|| {
                            metal("mesh set_primitive_data intrinsic has a non-constant data index")
                        })?;
                    (Some(data_index), 3usize)
                } else {
                    (None, 2usize)
                };
                let slot = find_slot(primitive_fields, kind, data_index).ok_or_else(|| {
                    metal(format!(
                        "mesh shader writes {kind} but mesh type metadata does not declare it"
                    ))
                })?;
                MeshAction::Field {
                    slot,
                    primitive: true,
                    value_arg,
                    index_arg: 1,
                    array_index_arg: None,
                    scalar: primitive_fields[slot].scalar,
                    components: primitive_fields[slot].components,
                    layout: primitive_fields[slot].layout.clone(),
                }
            }
            "index" => MeshAction::Index {
                index_arg: 1,
                vertex_arg: 2,
            },
            "count" => MeshAction::PrimitiveCount { count_arg: 1 },
            _ => continue,
        };
        plans.push(MeshCallPlan {
            instruction: instruction_index,
            action,
        });
    }
    if plans.is_empty() {
        return Err(metal("mesh function never writes its mesh output"));
    }
    Ok(plans)
}

struct BuiltinParams {
    params: Vec<u32>,
    metadata: Vec<AddedArgument<'static>>,
    indexes: Vec<(u32, bool)>,
    types: Vec<u32>,
}

fn builtin_params(
    module: &mut Module,
    entry: &interface::EntryPoint,
    global_index: usize,
    old_count: u32,
    kinds: &[(&'static str, u64)],
) -> Result<BuiltinParams> {
    let mut params = Vec::new();
    let mut metadata = Vec::new();
    let mut indexes = Vec::new();
    let mut types = Vec::new();
    for (kind, components) in kinds {
        if let Some(argument) = entry
            .arguments
            .iter()
            .find(|argument| argument.kind == *kind)
        {
            let ty = match module
                .types
                .get(module.globals[global_index].type_id as usize)
            {
                Some(Type::Function { params, .. }) => params
                    .get(argument.param_index as usize)
                    .copied()
                    .ok_or_else(|| metal("mesh shader builtin parameter type is missing"))?,
                _ => return Err(metal("function type is missing")),
            };
            indexes.push((argument.param_index, false));
            types.push(ty);
            continue;
        }
        let element = module.ensure_type(Type::Integer(32));
        let ty = if *components == 0 {
            element
        } else {
            module.ensure_type(Type::Vector {
                count: *components,
                element,
                scalable: false,
            })
        };
        let location = old_count + params.len() as u32 + 1;
        params.push(ty);
        types.push(ty);
        indexes.push((location, true));
        metadata.push(AddedArgument::Builtin {
            kind,
            type_name: if *components == 0 { "uint" } else { "uint3" },
            arg_name: "__lampas_mesh_builtin",
        });
    }
    Ok(BuiltinParams {
        params,
        metadata,
        indexes,
        types,
    })
}

fn extract_component(
    module: &Module,
    code: &mut Code,
    value: u32,
    vector_ty: u32,
    component: u32,
) -> Result<u32> {
    let element = match module.types.get(vector_ty as usize) {
        Some(Type::Vector { element, .. }) => *element,
        _ => vector_ty,
    };
    if element == vector_ty {
        return Ok(value);
    }
    extract_element(module, code, value, component, element)
}

fn meshlet_base_code(
    module: &Module,
    types: super::emit::Types,
    position: (u32, u32),
    dimensions: (u32, u32),
    stride_bytes: i64,
) -> Result<(Code, u32)> {
    let mut code = Code::new();
    let i32_ty = types.i32;
    let px = extract_component(module, &mut code, position.0, position.1, 0)?;
    let py = extract_component(module, &mut code, position.0, position.1, 1)?;
    let pz = extract_component(module, &mut code, position.0, position.1, 2)?;
    let dx = extract_component(module, &mut code, dimensions.0, dimensions.1, 0)?;
    let dy = extract_component(module, &mut code, dimensions.0, dimensions.1, 1)?;
    let zy = code.binop(BinopKind::Mul, i32_ty, pz, dy);
    let zy = code.binop(BinopKind::Add, i32_ty, zy, py);
    let zyx = code.binop(BinopKind::Mul, i32_ty, zy, dx);
    let meshlet = code.binop(BinopKind::Add, i32_ty, zyx, px);
    let stride = i32_id(module, stride_bytes)?;
    let base = code.binop(BinopKind::Mul, i32_ty, meshlet, stride);
    Ok((code, base))
}

pub fn instrument_mesh_output(
    bitcode: &[u8],
    function: &str,
    reserved_buffers: &[u32],
) -> Result<MeshOutputInstrumented> {
    validate_stage(TraceStage::Mesh, "mesh capture")?;
    let mut module = super::decode(bitcode)?;
    let parsed = interface::parse(&module);
    let entry = parsed
        .entry(function, Some(crate::reflect::ShaderStage::Mesh))
        .or_else(|| parsed.by_name(function))
        .cloned()
        .ok_or_else(|| {
            metal(format!(
                "Metal library has no mesh entry metadata for {function}"
            ))
        })?;
    let global_index = entry.global_index;
    let info = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.mesh")
        .and_then(|argument| argument.mesh.clone())
        .ok_or_else(|| {
            metal(format!(
                "mesh function {function} has no mesh output parameter"
            ))
        })?;
    let (mesh_output, vertex_fields, primitive_fields) = mesh_layout(&info)?;
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| {
            metal(format!(
                "Metal function {function} has no AIR function body"
            ))
        })?
        .clone();
    let calls = analyze_mesh(&module, &snapshot, &vertex_fields, &primitive_fields)?;
    let types = prepare_types(&mut module);
    let mut extra = vec![
        i64::from(mesh_output.meshlet_stride),
        i64::from(mesh_output.indices_bytes),
        i64::from(mesh_output.indices_per_primitive),
        i64::from(mesh_output.max_vertices),
        i64::from(mesh_output.max_primitives),
        i64::from(MESH_HEADER_BYTES),
        i64::from(MESH_COUNTS_OFFSET),
        4,
        8,
        i64::from(
            mesh_output
                .index_slot
                .as_ref()
                .map_or(0, |slot| slot.stride),
        ),
    ];
    for slot in mesh_output
        .vertex_slot
        .iter()
        .chain(mesh_output.primitive_slot.iter())
    {
        extra.push(i64::from(slot.offset));
        extra.push(i64::from(slot.stride));
        extra.push(i64::from(slot.array_length));
        for leaf in &slot.leaf {
            extra.push(i64::from(leaf.offset));
        }
    }
    ensure_common_constants(&mut module, &extra)?;
    let old_count = old_param_count(&module, global_index)?;
    let buffer_index = choose_buffer_index(&entry, reserved_buffers)?;
    let BuiltinParams {
        mut params,
        mut metadata,
        indexes,
        types: types_list,
    } = builtin_params(
        &mut module,
        &entry,
        global_index,
        old_count,
        &[
            ("air.threadgroup_position_in_grid", 3),
            ("air.threadgroups_per_grid", 3),
        ],
    )?;
    let mut all_params = vec![types.ptr1_i8];
    all_params.append(&mut params);
    let mut all_metadata = vec![AddedArgument::Buffer {
        location: buffer_index,
        type_name: "uchar",
        arg_name: "__lampas_mesh_buffer",
    }];
    all_metadata.append(&mut metadata);
    let added = append_arguments(
        &mut module,
        function,
        global_index,
        old_count,
        &all_params,
        &all_metadata,
    )?;
    let buffer_arg = added[0];
    let module_count = module.module_value_count();
    let mut builtin_values = Vec::new();
    for (position, (param_index, is_new)) in indexes.iter().enumerate() {
        if *is_new {
            builtin_values.push(added[position + 1]);
        } else {
            builtin_values.push(module_count + *param_index);
        }
    }
    let (setup, base_marker) = meshlet_base_code(
        &module,
        types,
        (builtin_values[0], types_list[0]),
        (builtin_values[1], types_list[1]),
        i64::from(mesh_output.meshlet_stride),
    )?;
    let setup_len = setup.items.len();
    let setup_results = {
        let mut editor = BodyEditor::new(&mut module, global_index)?;
        editor.insert(0, setup)?
    };
    let base_id = resolve_inserted(&setup_results, base_marker)?;
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| metal("function body is missing"))?
        .clone();
    let mut writes: Vec<(usize, Code)> = Vec::new();
    for call in &calls {
        let index = call.instruction + setup_len;
        let Instruction::Call { args, .. } = snapshot
            .instructions
            .get(index)
            .ok_or_else(|| metal("mesh intrinsic call is missing"))?
        else {
            return Err(metal("mesh intrinsic call changed"));
        };
        let mut code = Code::new();
        let mut writer = BufferWriter {
            module: &mut module,
            types,
            buffer: buffer_arg,
        };
        let i32_ty = writer.types.i32;
        match &call.action {
            MeshAction::Field {
                slot,
                primitive,
                value_arg,
                index_arg,
                array_index_arg,
                scalar,
                components,
                layout,
            } => {
                let slots = if *primitive {
                    &mesh_output.primitive_slot
                } else {
                    &mesh_output.vertex_slot
                };
                let slot = &slots[*slot];
                let value = *args
                    .get(*value_arg)
                    .ok_or_else(|| metal("mesh output intrinsic argument is missing"))?;
                let vertex = *args
                    .get(*index_arg)
                    .ok_or_else(|| metal("mesh output index argument is missing"))?;
                let value_ty = writer
                    .module
                    .value_type(Some(&snapshot), value)
                    .ok_or_else(|| metal("mesh output value type is missing"))?;
                let base = binop_add(
                    writer.module,
                    &mut code,
                    i32_ty,
                    base_id,
                    i64::from(slot.offset),
                )?;
                let scaled = binop_mul(
                    writer.module,
                    &mut code,
                    i32_ty,
                    vertex,
                    i64::from(slot.stride),
                )?;
                let offset = code.binop(BinopKind::Add, i32_ty, scaled, base);
                let leaf_offset = slot.leaf.first().map_or(0, |leaf| leaf.offset);
                let offset = if leaf_offset == 0 {
                    offset
                } else {
                    binop_add(
                        writer.module,
                        &mut code,
                        i32_ty,
                        offset,
                        i64::from(leaf_offset),
                    )?
                };
                let (offset, write_components) = match array_index_arg {
                    Some(array_index_arg) => {
                        let element_index = *args
                            .get(*array_index_arg)
                            .ok_or_else(|| metal("mesh output array index argument is missing"))?;
                        let element_ty =
                            writer
                                .module
                                .value_type(Some(&snapshot), element_index)
                                .ok_or_else(|| metal("mesh output array index type is missing"))?;
                        let element_index = match writer.module.types.get(element_ty as usize) {
                            Some(Type::Integer(32)) => element_index,
                            Some(Type::Integer(width)) if *width < 32 => {
                                code.cast(1, i32_ty, element_index)
                            }
                            Some(Type::Integer(_)) => code.cast(0, i32_ty, element_index),
                            _ => {
                                return Err(metal("mesh output array index is not an integer"));
                            }
                        };
                        let element_offset = binop_mul(
                            writer.module,
                            &mut code,
                            i32_ty,
                            element_index,
                            i64::from(scalar.size()),
                        )?;
                        let offset = code.binop(BinopKind::Add, i32_ty, offset, element_offset);
                        (offset, 1u32)
                    }
                    None => (offset, *components),
                };
                if array_index_arg.is_some() {
                    writer.write_components(
                        &mut code,
                        offset,
                        value,
                        value_ty,
                        *scalar,
                        write_components,
                    )?;
                } else {
                    writer.write_layout_value(
                        &mut code,
                        offset,
                        value,
                        value_ty,
                        layout,
                        write_components,
                    )?;
                }
            }
            MeshAction::Index {
                index_arg,
                vertex_arg,
            } => {
                let index_value = *args
                    .get(*index_arg)
                    .ok_or_else(|| metal("mesh index intrinsic argument is missing"))?;
                let vertex = *args
                    .get(*vertex_arg)
                    .ok_or_else(|| metal("mesh index vertex argument is missing"))?;
                let vertex_ty = writer
                    .module
                    .value_type(Some(&snapshot), vertex)
                    .ok_or_else(|| metal("mesh index vertex type is missing"))?;
                let vertex = match writer.module.types.get(vertex_ty as usize) {
                    Some(Type::Integer(8)) => code.cast(1, writer.types.i32, vertex),
                    Some(Type::Integer(32)) => vertex,
                    _ => return Err(metal("mesh set_index vertex has unsupported type")),
                };
                let indices_per_primitive = i64::from(mesh_output.indices_per_primitive);
                let stride = i64::from(
                    mesh_output
                        .index_slot
                        .as_ref()
                        .map_or(0, |slot| slot.stride),
                );
                let primitive = code.binop(
                    BinopKind::Udiv,
                    i32_ty,
                    index_value,
                    i32_id(writer.module, indices_per_primitive)?,
                );
                let corner = code.binop(
                    BinopKind::Urem,
                    i32_ty,
                    index_value,
                    i32_id(writer.module, indices_per_primitive)?,
                );
                let base = binop_add(
                    writer.module,
                    &mut code,
                    i32_ty,
                    base_id,
                    i64::from(MESH_HEADER_BYTES),
                )?;
                let primitive_offset =
                    binop_mul(writer.module, &mut code, i32_ty, primitive, stride)?;
                let corner_offset = binop_mul(writer.module, &mut code, i32_ty, corner, 4)?;
                let offset = code.binop(BinopKind::Add, i32_ty, primitive_offset, corner_offset);
                let offset = code.binop(BinopKind::Add, i32_ty, offset, base);
                writer.store_i32(&mut code, offset, vertex)?;
            }
            MeshAction::PrimitiveCount { count_arg } => {
                let count = *args
                    .get(*count_arg)
                    .ok_or_else(|| metal("mesh primitive count argument is missing"))?;
                let i32_ty = writer.types.i32;
                let vertices = i32_id(writer.module, i64::from(mesh_output.max_vertices))?;
                let count_offset = binop_add(
                    writer.module,
                    &mut code,
                    i32_ty,
                    base_id,
                    i64::from(MESH_COUNTS_OFFSET),
                )?;
                writer.store_i32(&mut code, count_offset, vertices)?;
                let primitive_offset = binop_add(
                    writer.module,
                    &mut code,
                    i32_ty,
                    base_id,
                    i64::from(MESH_COUNTS_OFFSET + 4),
                )?;
                writer.store_i32(&mut code, primitive_offset, count)?;
            }
        }
        writes.push((index + 1, code));
    }
    writes.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    for (index, code) in writes {
        let mut editor = BodyEditor::new(&mut module, global_index)?;
        editor.insert(index, code)?;
    }
    let encoded = super::encode(&module)?;
    Ok(MeshOutputInstrumented {
        bitcode: encoded,
        output: mesh_output,
        buffer_index,
    })
}

fn llvm_size_align(module: &Module, ty: u32, depth: u32) -> Result<(u32, u32)> {
    if depth > 32 {
        return Err(metal("mesh payload type nesting is too deep"));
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
                .ok_or(crate::error::Error::LayoutOverflow)?;
            let align = size.next_power_of_two().min(16).max(element_align);
            (size, align)
        }
        Some(Type::Array { count, element }) => {
            let (size, align) = llvm_size_align(module, *element, depth + 1)?;
            let total = size
                .checked_mul(*count as u32)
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
        _ => return Err(metal("mesh payload type is not sized")),
    })
}

fn gep_byte_offset(
    module: &Module,
    body: &FunctionBody,
    pointee_ty: u32,
    operands: &[u32],
) -> Result<i64> {
    let mut offset = 0i64;
    let mut ty = pointee_ty;
    for (position, operand) in operands.iter().enumerate() {
        let index = body_integer(module, body, *operand)
            .ok_or_else(|| metal("mesh payload pointer has a dynamic index"))?;
        if position == 0 {
            let (size, _) = llvm_size_align(module, ty, 0)?;
            offset = offset
                .checked_add(index.checked_mul(i64::from(size)).unwrap_or(i64::MAX))
                .ok_or(crate::error::Error::LayoutOverflow)?;
            continue;
        }
        match module.types.get(ty as usize) {
            Some(Type::Struct {
                elements, packed, ..
            }) => {
                let field = usize::try_from(index)
                    .ok()
                    .filter(|field| *field < elements.len())
                    .ok_or_else(|| metal("mesh payload field index is out of range"))?;
                let mut field_offset = 0u32;
                let mut max_align = 1u32;
                for (candidate, element) in elements.iter().enumerate() {
                    let (size, align) = llvm_size_align(module, *element, 0)?;
                    max_align = max_align.max(align);
                    if !packed {
                        field_offset = field_offset.div_ceil(align) * align;
                    }
                    if candidate == field {
                        break;
                    }
                    field_offset += size;
                }
                let _ = max_align;
                offset += i64::from(field_offset);
                ty = elements[field];
            }
            Some(Type::Array { element, .. }) | Some(Type::Vector { element, .. }) => {
                let (size, _) = llvm_size_align(module, *element, 0)?;
                offset += index * i64::from(size);
                ty = *element;
            }
            _ => return Err(metal("mesh payload pointer traverses a non-aggregate type")),
        }
    }
    Ok(offset)
}

struct ObjectStore {
    instruction: usize,
    offset: u32,
}

struct ObjectPlan {
    stores: Vec<ObjectStore>,
    grid_call: usize,
}

fn analyze_object(
    module: &Module,
    body: &FunctionBody,
    payload_arg: Option<u32>,
) -> Result<ObjectPlan> {
    let mut offsets: BTreeMap<u32, u32> = BTreeMap::new();
    if let Some(arg) = payload_arg {
        offsets.insert(arg, 0);
    }
    let mut stores = Vec::new();
    let mut grid_call = None;
    for (instruction_index, instruction) in body.instructions.iter().enumerate() {
        let result = body
            .instruction_values
            .get(instruction_index)
            .copied()
            .flatten();
        match instruction {
            Instruction::Gep {
                pointee_ty,
                operands,
                ..
            } => {
                let Some(base_offset) = offsets.get(&operands[0]).copied() else {
                    continue;
                };
                let delta = gep_byte_offset(module, body, *pointee_ty, &operands[1..])?;
                let delta = u32::try_from(delta)
                    .map_err(|_| metal("mesh object payload pointer offset is negative"))?;
                if let Some(result) = result {
                    let total = base_offset
                        .checked_add(delta)
                        .ok_or(crate::error::Error::LayoutOverflow)?;
                    offsets.insert(result, total);
                }
            }
            Instruction::Cast { operand, .. } => {
                if let (Some(offset), Some(result)) = (offsets.get(operand).copied(), result) {
                    offsets.insert(result, offset);
                }
            }
            Instruction::Store { pointer, .. } => {
                if let Some(offset) = offsets.get(pointer).copied() {
                    stores.push(ObjectStore {
                        instruction: instruction_index,
                        offset,
                    });
                }
            }
            Instruction::Call { callee, args, .. } => {
                if let Some(name) = super::emit::callee_name(module, *callee) {
                    if name == "air.set_threadgroups_per_grid_mesh_properties" {
                        grid_call = Some(instruction_index);
                    } else if payload_arg.is_some()
                        && args.iter().any(|arg| offsets.contains_key(arg))
                    {
                        return Err(metal(
                            "mesh object payload pointer escapes into a call and cannot be mirrored",
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    let grid_call = grid_call
        .ok_or_else(|| metal("mesh object function never calls set_threadgroups_per_grid"))?;
    Ok(ObjectPlan { stores, grid_call })
}

fn payload_leaves(
    module: &Module,
    layout: Option<&interface::LayoutInfo>,
    payload_type: Option<u32>,
) -> Result<Vec<OutputLeaf>> {
    fn flatten_llvm(
        module: &Module,
        ty: u32,
        base: u32,
        leaves: &mut Vec<OutputLeaf>,
        depth: u32,
    ) -> Result<()> {
        if depth > 32 {
            return Err(metal("mesh payload type nesting is too deep"));
        }
        if let Some((scalar, components)) = super::emit::llvm_scalar(module, ty) {
            let kind = if components == 1 {
                LeafKind::Scalar(scalar)
            } else {
                LeafKind::Vector {
                    scalar,
                    count: components,
                }
            };
            leaves.push(OutputLeaf {
                path: Vec::new(),
                offset: base,
                kind,
                member_built_in: None,
            });
            return Ok(());
        }
        match module.types.get(ty as usize) {
            Some(Type::Struct {
                elements, packed, ..
            }) => {
                let mut cursor = 0u32;
                for element in elements {
                    let (_, align) = llvm_size_align(module, *element, depth + 1)?;
                    if !packed {
                        cursor = cursor.div_ceil(align) * align;
                    }
                    flatten_llvm(module, *element, base + cursor, leaves, depth + 1)?;
                    let (size, _) = llvm_size_align(module, *element, depth + 1)?;
                    cursor = cursor
                        .checked_add(size)
                        .ok_or(crate::error::Error::LayoutOverflow)?;
                }
                Ok(())
            }
            Some(Type::Array { count, element }) => {
                let (size, _) = llvm_size_align(module, *element, depth + 1)?;
                for index in 0..*count as u32 {
                    flatten_llvm(module, *element, base + index * size, leaves, depth + 1)?;
                }
                Ok(())
            }
            _ => Err(metal("mesh payload type is not mirrorable")),
        }
    }
    let mut leaves = Vec::new();
    if let Some(layout) = layout {
        fn walk(
            layout: &interface::LayoutInfo,
            base: u32,
            leaves: &mut Vec<OutputLeaf>,
            depth: u32,
        ) -> Result<()> {
            if depth > 32 {
                return Err(metal("mesh payload layout nesting is too deep"));
            }
            for field in &layout.fields {
                if let Some(nested) = &field.nested {
                    walk(nested, base + field.offset, leaves, depth + 1)?;
                    continue;
                }
                let (scalar, components) = leaf_kind(&field.type_name)?;
                let packed = crate::layout::packed_bytes(scalar, components);
                let stride = if field.array_length > 0 {
                    field.size.max(packed)
                } else {
                    packed
                };
                let length = field.array_length.max(1);
                for index in 0..length {
                    let kind = if components == 1 {
                        LeafKind::Scalar(scalar)
                    } else {
                        LeafKind::Vector {
                            scalar,
                            count: components,
                        }
                    };
                    leaves.push(OutputLeaf {
                        path: Vec::new(),
                        offset: base + field.offset + index * stride,
                        kind,
                        member_built_in: None,
                    });
                }
            }
            Ok(())
        }
        walk(layout, 0, &mut leaves, 0)?;
        return Ok(leaves);
    }
    if let Some(ty) = payload_type {
        flatten_llvm(module, ty, 0, &mut leaves, 0)?;
    }
    Ok(leaves)
}

pub fn instrument_object_output(
    bitcode: &[u8],
    function: &str,
    reserved_buffers: &[u32],
) -> Result<ObjectOutputInstrumented> {
    validate_stage(TraceStage::Object, "object capture")?;
    let mut module = super::decode(bitcode)?;
    let parsed = interface::parse(&module);
    let entry = parsed
        .entry(function, Some(crate::reflect::ShaderStage::Object))
        .or_else(|| parsed.by_name(function))
        .cloned()
        .ok_or_else(|| {
            metal(format!(
                "Metal library has no object entry metadata for {function}"
            ))
        })?;
    let global_index = entry.global_index;
    let payload = entry
        .arguments
        .iter()
        .find(|argument| argument.kind == "air.payload");
    let payload_arg_index = payload.map(|argument| argument.param_index);
    let payload_type = payload.and_then(|argument| {
        let ty = match module
            .types
            .get(module.globals[global_index].type_id as usize)
        {
            Some(Type::Function { params, .. }) => {
                params.get(argument.param_index as usize).copied()
            }
            _ => None,
        }?;
        let Type::TypedPointer { pointee, .. } = module.types.get(ty as usize)? else {
            return None;
        };
        Some(*pointee)
    });
    let leaves = payload_leaves(
        &module,
        payload.and_then(|argument| argument.layout.as_ref()),
        payload_type,
    )?;
    let payload_bytes = align16(
        payload
            .and_then(|argument| argument.arg_type_size)
            .unwrap_or_else(|| {
                leaves
                    .iter()
                    .map(|leaf| leaf.offset + leaf.kind.size())
                    .max()
                    .unwrap_or(0)
            })
            .max(1),
    )?;
    if payload_bytes > 16384 {
        return Err(metal(
            "mesh object payload exceeds the 16 KiB platform limit",
        ));
    }
    let output = TaskOutput {
        slot_stride: align16(TASK_PAYLOAD_OFFSET + payload_bytes.max(16))?,
        counts_offset: TASK_COUNTS_OFFSET,
        payload_offset: TASK_PAYLOAD_OFFSET,
        payload_bytes,
        payload_leaf: leaves,
        spec_id: 0,
    };
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| {
            metal(format!(
                "Metal function {function} has no AIR function body"
            ))
        })?
        .clone();
    let original_count = module.module_value_count();
    let payload_arg = payload_arg_index.map(|index| original_count + index);
    let plan = analyze_object(&module, &snapshot, payload_arg)?;
    let types = prepare_types(&mut module);
    let mut extra = vec![
        i64::from(output.slot_stride),
        i64::from(TASK_PAYLOAD_OFFSET),
        i64::from(TASK_COUNTS_OFFSET),
        i64::from(payload_bytes),
    ];
    for store in &plan.stores {
        extra.push(i64::from(TASK_PAYLOAD_OFFSET + store.offset));
    }
    ensure_common_constants(&mut module, &extra)?;
    let old_count = old_param_count(&module, global_index)?;
    let buffer_index = choose_buffer_index(&entry, reserved_buffers)?;
    let BuiltinParams {
        mut params,
        mut metadata,
        indexes,
        types: types_list,
    } = builtin_params(
        &mut module,
        &entry,
        global_index,
        old_count,
        &[
            ("air.threadgroup_position_in_grid", 3),
            ("air.threadgroups_per_grid", 3),
        ],
    )?;
    let mut all_params = vec![types.ptr1_i8];
    all_params.append(&mut params);
    let mut all_metadata = vec![AddedArgument::Buffer {
        location: buffer_index,
        type_name: "uchar",
        arg_name: "__lampas_mesh_buffer",
    }];
    all_metadata.append(&mut metadata);
    let added = append_arguments(
        &mut module,
        function,
        global_index,
        old_count,
        &all_params,
        &all_metadata,
    )?;
    let buffer_arg = added[0];
    let module_count = module.module_value_count();
    let mut builtin_values = Vec::new();
    for (position, (param_index, is_new)) in indexes.iter().enumerate() {
        if *is_new {
            builtin_values.push(added[position + 1]);
        } else {
            builtin_values.push(module_count + *param_index);
        }
    }
    let (setup, base_marker) = meshlet_base_code(
        &module,
        types,
        (builtin_values[0], types_list[0]),
        (builtin_values[1], types_list[1]),
        i64::from(output.slot_stride),
    )?;
    let setup_len = setup.items.len();
    let setup_results = {
        let mut editor = BodyEditor::new(&mut module, global_index)?;
        editor.insert(0, setup)?
    };
    let base_id = resolve_inserted(&setup_results, base_marker)?;
    let snapshot = module
        .function_body(global_index)
        .ok_or_else(|| metal("function body is missing"))?
        .clone();
    let mut writes: Vec<(usize, Code)> = Vec::new();
    {
        let grid_index = plan.grid_call + setup_len;
        let Instruction::Call { args, .. } = snapshot
            .instructions
            .get(grid_index)
            .ok_or_else(|| metal("mesh grid call is missing"))?
        else {
            return Err(metal("mesh grid call changed"));
        };
        let grid = *args
            .get(1)
            .ok_or_else(|| metal("mesh grid call has no grid argument"))?;
        let grid_ty = module
            .value_type(Some(&snapshot), grid)
            .ok_or_else(|| metal("mesh grid argument type is missing"))?;
        let mut code = Code::new();
        let mut writer = BufferWriter {
            module: &mut module,
            types,
            buffer: buffer_arg,
        };
        let element = match writer.module.types.get(grid_ty as usize) {
            Some(Type::Vector { element, .. }) => *element,
            _ => grid_ty,
        };
        for axis in 0..3u32 {
            let value = if element == grid_ty {
                grid
            } else {
                extract_element(writer.module, &mut code, grid, axis, element)?
            };
            let offset = binop_add(
                writer.module,
                &mut code,
                writer.types.i32,
                base_id,
                i64::from(TASK_COUNTS_OFFSET + axis * 4),
            )?;
            writer.store_i32(&mut code, offset, value)?;
        }
        writes.push((grid_index + 1, code));
    }
    for store in &plan.stores {
        let index = store.instruction + setup_len;
        let Instruction::Store { value, .. } = snapshot
            .instructions
            .get(index)
            .ok_or_else(|| metal("mesh payload store is missing"))?
        else {
            return Err(metal("mesh payload store changed"));
        };
        let value_ty = module
            .value_type(Some(&snapshot), *value)
            .ok_or_else(|| metal("mesh payload store type is missing"))?;
        let (scalar, components) = super::emit::llvm_scalar(&module, value_ty)
            .ok_or_else(|| metal("mesh payload store type is not a scalar or vector"))?;
        let mut code = Code::new();
        let mut writer = BufferWriter {
            module: &mut module,
            types,
            buffer: buffer_arg,
        };
        let offset = binop_add(
            writer.module,
            &mut code,
            writer.types.i32,
            base_id,
            i64::from(TASK_PAYLOAD_OFFSET + store.offset),
        )?;
        writer.write_components(&mut code, offset, *value, value_ty, scalar, components)?;
        writes.push((index + 1, code));
    }
    writes.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    for (index, code) in writes {
        let mut editor = BodyEditor::new(&mut module, global_index)?;
        editor.insert(index, code)?;
    }
    let encoded = super::encode(&module)?;
    Ok(ObjectOutputInstrumented {
        bitcode: encoded,
        output,
        buffer_index,
    })
}
