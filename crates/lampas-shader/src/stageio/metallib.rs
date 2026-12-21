use super::{StageColumn, StageIo, vector_format};
use crate::error::Result;
use crate::interface::ScalarKind;
use crate::metallib::air;
use crate::metallib::air::interface::{ArgumentDescriptor, LayoutInfo, MeshInfo, OutputDescriptor};
use crate::metallib::container::Library;
use crate::reflect::ShaderStage;

fn type_format(type_name: &str) -> (String, u8) {
    let clean = type_name
        .trim()
        .trim_start_matches("metal::")
        .trim_start_matches("packed_");
    let bases = [
        ("float", ScalarKind::Float, 32u32),
        ("half", ScalarKind::Float, 16),
        ("double", ScalarKind::Float, 64),
        ("uint", ScalarKind::UnsignedInt, 32),
        ("ushort", ScalarKind::UnsignedInt, 16),
        ("uchar", ScalarKind::UnsignedInt, 8),
        ("ulong", ScalarKind::UnsignedInt, 64),
        ("int", ScalarKind::SignedInt, 32),
        ("short", ScalarKind::SignedInt, 16),
        ("char", ScalarKind::SignedInt, 8),
        ("long", ScalarKind::SignedInt, 64),
        ("bool", ScalarKind::Bool, 32),
    ];
    for (name, kind, width) in bases {
        if let Some(rest) = clean.strip_prefix(name) {
            if rest.is_empty() {
                return (vector_format(kind, width, 1), 1);
            }
            if let Ok(count) = rest.parse::<u32>()
                && (2..=4).contains(&count)
            {
                return (vector_format(kind, width, count), count as u8);
            }
            if let Some((columns, rows)) = rest.split_once('x')
                && let (Ok(columns), Ok(rows)) = (columns.parse::<u32>(), rows.parse::<u32>())
                && (2..=4).contains(&columns)
                && (2..=4).contains(&rows)
            {
                let label = match kind {
                    ScalarKind::Float => "float",
                    ScalarKind::SignedInt => "int",
                    ScalarKind::UnsignedInt => "uint",
                    ScalarKind::Bool => "bool",
                    ScalarKind::BFloat16 => "bfloat16",
                    ScalarKind::Float8E4M3 => "float8_e4m3",
                    ScalarKind::Float8E5M2 => "float8_e5m2",
                    ScalarKind::Float6E2M3 => "float6_e2m3",
                    ScalarKind::Float6E3M2 => "float6_e3m2",
                    ScalarKind::Float4E2M1 => "float4_e2m1",
                    ScalarKind::Float8E8M0 => "float8_e8m0",
                    ScalarKind::MxInt8 => "mxint8",
                };
                return (format!("{label}{columns}x{rows}"), rows.min(4) as u8);
            }
        }
    }
    (clean.to_owned(), 0)
}

fn builtin_of_output(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "air.position" => "Position",
        "air.point_size" => "PointSize",
        "air.clip_distance" => "ClipDistance",
        "air.mesh_vertex_data" => "MeshVertexData",
        "air.mesh_primitive_data" => "MeshPrimitiveData",
        "air.depth" | "air.depth_less_equal" | "air.depth_greater_equal" => "Depth",
        "air.render_target" => return None,
        _ => return None,
    })
}

fn output_columns(
    outputs: &[OutputDescriptor],
    per_primitive: bool,
    target: &mut Vec<StageColumn>,
) -> Result<()> {
    for output in outputs {
        let builtin = builtin_of_output(&output.kind);
        let (format, components) = output
            .type_name
            .as_deref()
            .map(type_format)
            .unwrap_or_else(|| (output.kind.clone(), 0));
        let name = output
            .name
            .clone()
            .filter(|name| !name.is_empty())
            .or_else(|| builtin.map(str::to_owned))
            .unwrap_or_else(|| output.kind.clone());
        StageColumn::push(
            target,
            StageColumn {
                name,
                semantic: None,
                location: if builtin.is_some() {
                    None
                } else {
                    output.location_index.or(output.render_target)
                },
                component: None,
                format,
                builtin: builtin.map(str::to_owned),
                components,
                array: None,
                patch: false,
                per_primitive,
                flat: false,
            },
        )?;
    }
    Ok(())
}

fn layout_columns(
    layout: &LayoutInfo,
    prefix: &str,
    array: Option<u32>,
    per_primitive: bool,
    target: &mut Vec<StageColumn>,
) -> Result<()> {
    for field in &layout.fields {
        let name = if prefix.is_empty() {
            field.name.clone()
        } else {
            format!("{prefix}.{}", field.name)
        };
        if let Some(nested) = &field.nested {
            layout_columns(
                nested,
                &name,
                array.or((field.array_length > 1).then_some(field.array_length)),
                per_primitive,
                target,
            )?;
            continue;
        }
        let (format, components) = type_format(&field.type_name);
        StageColumn::push(
            target,
            StageColumn {
                name,
                semantic: None,
                location: None,
                component: None,
                format,
                builtin: None,
                components,
                array: array.or((field.array_length > 1).then_some(field.array_length)),
                patch: false,
                per_primitive,
                flat: false,
            },
        )?;
    }
    Ok(())
}

fn argument_builtin(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "air.vertex_id" => "VertexId",
        "air.instance_id" => "InstanceId",
        "air.base_vertex" => "BaseVertex",
        "air.base_instance" => "BaseInstance",
        "air.primitive_id" => "PrimitiveId",
        "air.front_facing" => "FrontFacing",
        "air.point_coord" => "PointCoord",
        "air.sample_id" => "SampleId",
        "air.sample_mask" => "SampleMask",
        "air.barycentric_coord" => "BarycentricCoord",
        "air.position_in_patch" => "PositionInPatch",
        "air.patch_id" => "PatchId",
        "air.viewport_array_index" => "ViewportIndex",
        "air.thread_position_in_grid" => "ThreadPositionInGrid",
        "air.thread_position_in_threadgroup" => "ThreadPositionInThreadgroup",
        "air.threadgroup_position_in_grid" => "ThreadgroupPositionInGrid",
        "air.thread_index_in_threadgroup" => "ThreadIndexInThreadgroup",
        "air.threadgroups_per_grid" => "ThreadgroupsPerGrid",
        "air.threads_per_threadgroup" => "ThreadsPerThreadgroup",
        "air.thread_index_in_simdgroup" => "ThreadIndexInSimdgroup",
        "air.simdgroup_index_in_threadgroup" => "SimdgroupIndexInThreadgroup",
        "air.threads_per_simdgroup" => "ThreadsPerSimdgroup",
        "air.simdgroups_per_threadgroup" => "SimdgroupsPerThreadgroup",
        _ => return None,
    })
}

fn mesh_columns(mesh: &MeshInfo, target: &mut Vec<StageColumn>) -> Result<()> {
    output_columns(&mesh.vertex_outputs, false, target)?;
    output_columns(&mesh.primitive_outputs, true, target)
}

fn argument_columns(argument: &ArgumentDescriptor, target: &mut Vec<StageColumn>) -> Result<()> {
    if let Some(mesh) = &argument.mesh {
        return mesh_columns(mesh, target);
    }
    if let Some(builtin) = argument_builtin(&argument.kind) {
        let (format, components) = argument
            .arg_type_name
            .as_deref()
            .map(type_format)
            .unwrap_or_else(|| ("uint".to_owned(), 1));
        return StageColumn::push(
            target,
            StageColumn {
                name: argument
                    .arg_name
                    .clone()
                    .unwrap_or_else(|| builtin.to_owned()),
                semantic: None,
                location: None,
                component: None,
                format,
                builtin: Some(builtin.to_owned()),
                components,
                array: None,
                patch: false,
                per_primitive: false,
                flat: false,
            },
        );
    }
    if let Some(layout) = &argument.layout {
        layout_columns(
            layout,
            "",
            argument.location_count.filter(|count| *count > 1),
            false,
            target,
        )?;
    }
    Ok(())
}

fn input_arguments(argument: &ArgumentDescriptor) -> bool {
    argument.layout.is_some()
        || argument_builtin(&argument.kind).is_some()
        || argument.kind.contains("input")
        || argument.kind.contains("stage")
        || argument.kind.contains("vertex")
}

fn payload_argument(argument: &ArgumentDescriptor) -> bool {
    argument.kind == "air.payload" || argument.kind.contains("payload")
}

pub(super) fn stage_io_entry(
    stage: ShaderStage,
    outputs: &[OutputDescriptor],
    arguments: &[ArgumentDescriptor],
) -> Result<StageIo> {
    let mut io = StageIo::default();
    output_columns(outputs, false, &mut io.outputs)?;
    for argument in arguments {
        if argument.mesh.is_some() {
            argument_columns(argument, &mut io.outputs)?;
            continue;
        }
        if payload_argument(argument) {
            if stage == ShaderStage::Object {
                argument_columns(argument, &mut io.outputs)?;
            } else {
                argument_columns(argument, &mut io.inputs)?;
            }
            continue;
        }
        if input_arguments(argument) {
            argument_columns(argument, &mut io.inputs)?;
        }
    }
    Ok(io)
}

pub fn metallib(data: &[u8], function: &str) -> Result<Option<StageIo>> {
    let library = Library::parse(data)?;
    let Some(entry) = library
        .functions
        .iter()
        .find(|entry| entry.name == function)
    else {
        return Ok(None);
    };
    let Some(bitcode) = &entry.bitcode else {
        return Ok(None);
    };
    let module = air::decode(bitcode)?;
    let interface = air::interface::parse(&module);
    let Some(entry) = interface.entry(function, None) else {
        return Ok(None);
    };
    Ok(Some(stage_io_entry(
        entry.stage,
        &entry.outputs,
        &entry.arguments,
    )?))
}
