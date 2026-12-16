use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use crate::meshout::{LeafKind, OutputLeaf};
use crate::trace::Invocation;
use crate::vsout::{VertexMapping, VertexOutput, VertexSlot, pack_slot_offsets};

use super::trace::{ModuleText, module_start, parse_tagged_u32, split_top_level};

#[derive(Clone, Debug, PartialEq)]
pub struct InstrumentedVertex {
    pub ir: String,
    pub output: VertexOutput,
    pub uav_slot: u32,
}

struct SignatureRow {
    sig_id: u32,
    semantic: String,
    comp_type: i64,
    rows: u32,
    start_row: u32,
    start_col: u32,
    cols: u32,
}

impl SignatureRow {
    fn scalar(&self) -> Result<ScalarType> {
        super::metadata::scalar_for(self.comp_type).ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "vertex output {} uses component type {}",
                self.semantic, self.comp_type
            ))
        })
    }
}

fn output_rows(module: &ModuleText, entry_node: u32) -> Result<Vec<SignatureRow>> {
    let (_, elements) = module.signature_elements(entry_node, 1)?;
    let mut rows = Vec::new();
    for element in &elements {
        let fields = &element.fields;
        let comp_type = fields
            .get(5)
            .and_then(|token| parse_tagged_u32(token))
            .map(i64::from)
            .unwrap_or(super::metadata::COMP_TYPE_F32);
        let rows_count = fields
            .get(6)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(1)
            .max(1);
        let cols = fields
            .get(7)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(4);
        let start_row = fields
            .get(8)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(0);
        let start_col = fields
            .get(9)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(0);
        rows.push(SignatureRow {
            sig_id: element.sig_id,
            semantic: element.name.clone(),
            comp_type,
            rows: rows_count,
            start_row,
            start_col,
            cols: cols.clamp(1, 4),
        });
    }
    Ok(rows)
}

struct OutputStore {
    line: usize,
    sig: u32,
    row: u32,
    col: u32,
    suffix: String,
    value: String,
}

fn constant_i32(token: &str) -> Option<u32> {
    token.trim().strip_prefix("i32 ")?.trim().parse().ok()
}

fn constant_i8(token: &str) -> Option<u32> {
    token.trim().strip_prefix("i8 ")?.trim().parse().ok()
}

fn parse_store_output(line: &str) -> Option<OutputStore> {
    let trimmed = line.trim().trim_end_matches(';');
    let rest = trimmed.strip_prefix("call void @dx.op.storeOutput.")?;
    let (suffix, operands) = rest.split_once('(')?;
    let inner = operands.strip_suffix(')').unwrap_or(operands);
    let tokens = split_top_level(inner);
    if tokens.len() < 5 {
        return None;
    }
    Some(OutputStore {
        line: 0,
        sig: constant_i32(tokens.get(1)?)?,
        row: constant_i32(tokens.get(2)?)?,
        col: constant_i8(tokens.get(3)?)?,
        suffix: suffix.to_owned(),
        value: tokens[4].clone(),
    })
}

fn store_scalar(suffix: &str) -> Option<ScalarType> {
    Some(match suffix {
        "i1" => ScalarType {
            kind: ScalarKind::Bool,
            width: 32,
        },
        "i16" => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 16,
        },
        "i32" => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32,
        },
        "i64" => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 64,
        },
        "f16" => ScalarType {
            kind: ScalarKind::Float,
            width: 16,
        },
        "f32" => ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        },
        "f64" => ScalarType {
            kind: ScalarKind::Float,
            width: 64,
        },
        _ => return None,
    })
}

fn scalar_ir_type(suffix: &str) -> &'static str {
    match suffix {
        "i1" => "i1",
        "i16" => "i16",
        "i32" => "i32",
        "i64" => "i64",
        "f16" => "half",
        "f32" => "float",
        "f64" => "double",
        _ => "i32",
    }
}

fn semantic_built_in(name: &str) -> Option<MeshBuiltIn> {
    let normalized = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match normalized {
        "SV_Position" | "SV_POSITION" => Some(MeshBuiltIn::Position),
        "SV_ClipDistance" | "SV_CLIPDISTANCE" => Some(MeshBuiltIn::ClipDistance),
        "SV_CullDistance" | "SV_CULLDISTANCE" => Some(MeshBuiltIn::CullDistance),
        _ => None,
    }
}

pub fn instrument(
    ir: &str,
    mapping: &VertexMapping,
    reserved_uav_slots: u32,
) -> Result<InstrumentedVertex> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let mut module = ModuleText::parse(&lines[start..])?;
    let entry_node = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let entry = module
        .entry_point_from_node(entry_node)?
        .ok_or(Error::DxilMalformed("missing entry point function"))?;
    match module.entry_stage(&entry)? {
        Some(crate::trace::TraceStage::Vertex) => {}
        Some(stage) => {
            return Err(Error::DxilUnsupported(format!(
                "vertex output export requires a vertex shader, not {}",
                stage.name()
            )));
        }
        None => {
            return Err(Error::DxilUnsupported(
                "vertex output export cannot determine the shader stage".to_owned(),
            ));
        }
    }
    if module.is_library() {
        return Err(Error::DxilUnsupported(
            "vertex output export does not apply to library shaders".to_owned(),
        ));
    }
    let rows = output_rows(&module, entry_node)?;
    if rows.is_empty() {
        return Err(Error::DxilUnsupported(
            "vertex shader output signature is empty".to_owned(),
        ));
    }
    let mut slots: Vec<VertexSlot> = Vec::new();
    for row in &rows {
        let scalar = row.scalar()?;
        let mut leaf = Vec::with_capacity(row.rows as usize);
        for index in 0..row.rows {
            leaf.push(OutputLeaf {
                path: vec![index],
                offset: index * 16,
                kind: LeafKind::Vector {
                    scalar,
                    count: row.cols,
                },
                member_built_in: None,
            });
        }
        slots.push(VertexSlot {
            variable: row.sig_id,
            name: row.semantic.clone(),
            location: Some(row.start_row),
            component: Some(row.start_col),
            built_in: semantic_built_in(&row.semantic),
            flat: matches!(
                scalar.kind,
                ScalarKind::SignedInt | ScalarKind::UnsignedInt | ScalarKind::Bool
            ),
            offset: 0,
            leaf,
        });
    }
    let stride = pack_slot_offsets(&mut slots)?;
    let library = false;
    let resource = module.add_trace_uav(entry_node, reserved_uav_slots, library)?;
    module.ensure_shader_flags(
        entry_node,
        Invocation::Vertex {
            vertex: 0,
            instance: 0,
        },
    )?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle_lines = module.handle_access(&resource, binding, library, "vo.")?;
    module.ensure_declaration(
        "declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32)",
        "nounwind readnone",
    );
    module.ensure_declaration(
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );
    let vertex_sig = module.ensure_signature_element(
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
    let instance_sig = module.ensure_signature_element(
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
    let function_start = module
        .body
        .iter()
        .position(|line| {
            line.starts_with("define ")
                && super::trace::function_definition_symbol(line)
                    .is_some_and(|name| name == entry.symbol)
        })
        .ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "entry function @{} has no definition",
                entry.symbol
            ))
        })?;
    let function_end = module.body[function_start + 1..]
        .iter()
        .position(|line| line.trim() == "}")
        .map(|offset| function_start + 1 + offset)
        .ok_or(Error::DxilMalformed("unterminated function definition"))?;
    let mut stores: Vec<OutputStore> = Vec::new();
    for (absolute, body_line) in module.body[function_start..function_end].iter().enumerate() {
        if let Some(store) = parse_store_output(body_line) {
            stores.push(OutputStore {
                line: function_start + absolute,
                ..store
            });
        }
    }
    if stores.is_empty() {
        return Err(Error::DxilUnsupported(
            "vertex shader never stores its outputs".to_owned(),
        ));
    }
    let mut prologue = handle_lines;
    prologue.push(format!(
        "  %vo.vid = call i32 @dx.op.loadInput.i32(i32 4, i32 {vertex_sig}, i32 0, i8 0, i32 undef)"
    ));
    prologue.push(format!(
        "  %vo.iid = call i32 @dx.op.loadInput.i32(i32 4, i32 {instance_sig}, i32 0, i8 0, i32 undef)"
    ));
    prologue.push(format!(
        "  %vo.rv = sub i32 %vo.vid, {}",
        mapping.vertex_base
    ));
    prologue.push(format!(
        "  %vo.ri = sub i32 %vo.iid, {}",
        mapping.instance_base
    ));
    prologue.push(format!(
        "  %vo.is = mul i32 %vo.ri, {}",
        mapping.span.max(1)
    ));
    prologue.push("  %vo.slot = add i32 %vo.is, %vo.rv".to_owned());
    prologue.push(format!("  %vo.byte = mul i32 %vo.slot, {stride}"));
    let mut emission: std::collections::BTreeMap<usize, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut needs_i64_store = false;
    for (emit_index, store) in stores.iter().enumerate() {
        let slot_index = slots
            .iter()
            .position(|slot| slot.variable == store.sig)
            .ok_or_else(|| {
                Error::DxilUnsupported(format!(
                    "vertex output store references unknown signature element {}",
                    store.sig
                ))
            })?;
        let slot = &slots[slot_index];
        let row = rows
            .iter()
            .find(|row| row.sig_id == store.sig)
            .ok_or(Error::DxilMalformed("output signature row lookup"))?;
        let row_index = store.row.checked_sub(row.start_row).ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "vertex output store row {} precedes element start row {}",
                store.row, row.start_row
            ))
        })?;
        if row_index as usize >= slot.leaf.len() {
            return Err(Error::DxilUnsupported(format!(
                "vertex output store row {} lies outside element {}",
                store.row, store.sig
            )));
        }
        let scalar = store_scalar(&store.suffix).ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "vertex output store uses unsupported value type {}",
                store.suffix
            ))
        })?;
        if scalar.width == 64 {
            needs_i64_store = true;
        }
        let column = store.col.checked_sub(row.start_col).ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "vertex output store column {} precedes element start column {}",
                store.col, row.start_col
            ))
        })?;
        let byte_offset =
            slot.offset + slot.leaf[row_index as usize].offset + column * scalar.size();
        let value_ir = scalar_ir_type(&store.suffix);
        let converted = format!("%vo.c{emit_index}");
        let address = format!("%vo.a{emit_index}");
        let mut lines = vec![format!("  {address} = add i32 %vo.byte, {byte_offset}")];
        match (value_ir, scalar.width) {
            ("float", _) => {
                lines.push(format!(
                    "  {converted} = bitcast float {} to i32",
                    store.value
                ));
            }
            ("double", _) => {
                lines.push(format!(
                    "  {converted} = bitcast double {} to i64",
                    store.value
                ));
            }
            ("half", _) => {
                lines.push(format!(
                    "  {converted}h = bitcast half {} to i16",
                    store.value
                ));
                lines.push(format!("  {converted} = zext i16 {converted}h to i32"));
            }
            ("i1", _) => {
                lines.push(format!("  {converted} = zext i1 {} to i32", store.value));
            }
            ("i16", _) => {
                lines.push(format!("  {converted} = zext i16 {} to i32", store.value));
            }
            (_, 64) => {
                lines.push(format!("  {converted} = add i64 {}, 0", store.value));
            }
            _ => {
                lines.push(format!("  {converted} = add i32 {}, 0", store.value));
            }
        }
        let store_suffix = if scalar.width == 64 { "i64" } else { "i32" };
        lines.push(format!(
            "  call void @dx.op.bufferStore.{store_suffix}(i32 69, %dx.types.Handle %vo.h, i32 {address}, i32 undef, {store_suffix} {converted}, {store_suffix} undef, {store_suffix} undef, {store_suffix} undef, i8 1)"
        ));
        emission.entry(store.line).or_default().extend(lines);
    }
    if needs_i64_store {
        module.ensure_declaration(
            "declare void @dx.op.bufferStore.i64(i32, %dx.types.Handle, i32, i32, i64, i64, i64, i64, i8)",
            "nounwind",
        );
    }
    let mut body: Vec<String> = Vec::new();
    let mut prologue_inserted = false;
    for (absolute, source_line) in module.body[function_start..function_end].iter().enumerate() {
        let index = function_start + absolute;
        let line = source_line.clone();
        if !prologue_inserted && is_executable_entry_line(&line) {
            body.extend(prologue.iter().cloned());
            prologue_inserted = true;
        }
        body.push(line);
        if let Some(lines) = emission.remove(&index) {
            body.extend(lines);
        }
    }
    if !prologue_inserted {
        body.extend(prologue.iter().cloned());
    }
    module.body.splice(function_start..function_end, body);
    let ir = module.finish();
    Ok(InstrumentedVertex {
        ir,
        output: VertexOutput {
            stride,
            slot: slots,
            spec_id: 0,
        },
        uav_slot: resource.slot,
    })
}

fn is_executable_entry_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with(';') {
        return false;
    }
    trimmed.starts_with(|c: char| c == '%' || c.is_ascii_alphabetic())
        && !(trimmed.starts_with('%')
            && trimmed
                .split_once(" = ")
                .is_some_and(|(_, rest)| rest.starts_with("alloca ")))
}

pub fn slot_index_of(mapping: &VertexMapping, instance: u32, vertex_index: u32) -> u64 {
    crate::vsout::slot_index_of(mapping, instance, vertex_index)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERTEX_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.RWByteAddressBuffer = type { i32 }

define void @main() {
  %1 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 0, float %1)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 1, float %1)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 2, float %1)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 3, float %1)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 1, i8 0, float %1)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 1, i8 1, float %1)
  ret void
}

declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32) #0
declare void @dx.op.storeOutput.f32(i32, i32, i32, i8, float) #1

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!2}
!dx.resources = !{!3}
!dx.entryPoints = !{!7}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{!"vs", i32 6, i32 0}
!3 = !{null, null, null, null}
!7 = !{void ()* @main, !"main", !8, !3, !15}
!8 = !{!9, !11, null}
!9 = !{!10}
!10 = !{i32 0, !"TEXCOORD", i8 9, i8 0, !14, i8 2, i32 1, i8 2, i8 0, i8 0, !16}
!11 = !{!12, !13}
!12 = !{i32 0, !"COLOR", i8 9, i8 0, !14, i8 2, i32 1, i8 2, i8 1, i8 0, !16}
!13 = !{i32 1, !"SV_Position", i8 9, i8 3, !14, i8 4, i32 1, i8 4, i8 0, i8 0, !16}
!14 = !{i32 0}
!15 = !{i32 0, i64 16}
!16 = !{i32 3, i32 15}
"#;

    #[test]
    fn parses_output_signature_rows() {
        let lines: Vec<&str> = VERTEX_IR.lines().collect();
        let start = module_start(&lines).expect("module start");
        let module = ModuleText::parse(&lines[start..]).expect("module");
        let rows = output_rows(&module, 7).expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].semantic, "COLOR");
        assert_eq!(rows[0].cols, 2);
        assert_eq!(rows[0].start_row, 1);
        assert_eq!(rows[1].semantic, "SV_Position");
        assert_eq!(rows[1].cols, 4);
        assert_eq!(rows[1].start_row, 0);
    }

    #[test]
    fn instruments_vertex_output_stores_with_slot_math() {
        let mapping = VertexMapping {
            span: 24,
            vertex_base: 3,
            instance_base: 1,
        };
        let result = instrument(VERTEX_IR, &mapping, 0).expect("instrumented");
        assert_eq!(result.output.stride % 16, 0);
        assert_eq!(result.output.slot.len(), 2);
        let position = result
            .output
            .slot
            .iter()
            .find(|slot| slot.name == "SV_Position")
            .expect("position slot");
        assert_eq!(position.built_in, Some(MeshBuiltIn::Position));
        assert!(result.ir.contains("dx.op.bufferStore.i32"));
        assert!(
            result
                .ir
                .contains("%vo.vid = call i32 @dx.op.loadInput.i32")
        );
        assert!(
            result
                .ir
                .contains("%vo.iid = call i32 @dx.op.loadInput.i32")
        );
        assert!(result.ir.contains("sub i32 %vo.vid, 3"));
        assert!(result.ir.contains("sub i32 %vo.iid, 1"));
        assert!(result.ir.contains("mul i32 %vo.ri, 24"));
        assert!(
            result
                .ir
                .contains(&format!("mul i32 %vo.slot, {}", result.output.stride))
        );
        assert_eq!(result.ir.matches("call void @dx.op.bufferStore").count(), 6);
        assert!(result.ir.contains("SV_VertexID"));
        assert!(result.ir.contains("SV_InstanceID"));
        let store_lines: Vec<usize> = result
            .ir
            .lines()
            .enumerate()
            .filter_map(|(index, line)| {
                line.trim_start()
                    .starts_with("call void @dx.op.bufferStore")
                    .then_some(index)
            })
            .collect();
        assert_eq!(store_lines.len(), 6);
        let ret_line = result
            .ir
            .lines()
            .position(|line| line.trim() == "ret void")
            .expect("ret");
        assert!(store_lines.iter().all(|line| *line < ret_line));
    }

    #[test]
    fn rejects_non_vertex_and_outputless_shaders() {
        let fragment = VERTEX_IR.replace("!\"vs\"", "!\"ps\"");
        assert!(matches!(
            instrument(
                &fragment,
                &VertexMapping {
                    span: 1,
                    vertex_base: 0,
                    instance_base: 0
                },
                0
            ),
            Err(Error::DxilUnsupported(_))
        ));
        let empty = r#"target datalayout = "e-m:e-p:32:32"
target triple = "dxil-ms-dx"

define void @main() {
  ret void
}

!dx.shaderModel = !{!0}
!dx.entryPoints = !{!1}
!0 = !{!"vs", i32 6, i32 0}
!1 = !{void ()* @main, !"main", null, null, null}
"#;
        assert!(matches!(
            instrument(
                empty,
                &VertexMapping {
                    span: 1,
                    vertex_base: 0,
                    instance_base: 0
                },
                0
            ),
            Err(Error::DxilUnsupported(_))
        ));
    }

    #[test]
    fn slot_index_math_matches_mapping() {
        let mapping = VertexMapping {
            span: 10,
            vertex_base: 5,
            instance_base: 2,
        };
        assert_eq!(slot_index_of(&mapping, 2, 5), 0);
        assert_eq!(slot_index_of(&mapping, 2, 7), 2);
        assert_eq!(slot_index_of(&mapping, 3, 5), 10);
        assert_eq!(slot_index_of(&mapping, 4, 9), 24);
    }

    #[test]
    fn packs_slot_offsets_with_scalar_alignment() {
        let scalar = ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        };
        let mut slots = vec![
            VertexSlot {
                variable: 0,
                name: "A".to_owned(),
                location: None,
                component: None,
                built_in: None,
                flat: false,
                offset: 0,
                leaf: vec![OutputLeaf {
                    path: vec![0],
                    offset: 0,
                    kind: LeafKind::Vector { scalar, count: 4 },
                    member_built_in: None,
                }],
            },
            VertexSlot {
                variable: 1,
                name: "B".to_owned(),
                location: None,
                component: None,
                built_in: None,
                flat: false,
                offset: 0,
                leaf: vec![OutputLeaf {
                    path: vec![0],
                    offset: 0,
                    kind: LeafKind::Vector { scalar, count: 2 },
                    member_built_in: None,
                }],
            },
        ];
        let stride = pack_slot_offsets(&mut slots).expect("stride");
        assert_eq!(slots[0].offset, 0);
        assert_eq!(slots[1].offset, 16);
        assert_eq!(stride, 32);
    }
}
