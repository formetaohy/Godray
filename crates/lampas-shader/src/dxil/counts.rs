use crate::counts::Plan;
use crate::error::{Error, Result};
use crate::trace::TraceStage;

use super::text::{EntryPoint, ModuleText, function_definition_symbol};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub ir: String,
    pub plan: Plan,
    pub uav_slot: u32,
    pub buffer_bytes: u64,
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

pub fn instrument(ir: &str, reserved_uav_slots: u32) -> Result<Instrumented> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry_node = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let entry = module
        .entry_point_from_node(entry_node)?
        .ok_or(Error::DxilMalformed("missing entry point function"))?;
    let stage = module
        .entry_stage(&entry)?
        .ok_or(Error::DxilMalformed("missing entry point stage"))?;
    instrument_module(module, entry, stage, reserved_uav_slots)
}

pub fn instrument_library(
    ir: &str,
    export: &str,
    stage: TraceStage,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module.library_entry(export, stage)?;
    instrument_module(module, entry, stage, reserved_uav_slots)
}

fn is_phi(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with('%')
        && trimmed
            .split_once(" = ")
            .is_some_and(|(_, rest)| rest.starts_with("phi "))
}

fn label_line(line: &str) -> bool {
    line.trim_start().starts_with("; <label>:")
}

fn instruction_line(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && !trimmed.starts_with(';') && trimmed != "}" && !is_phi(trimmed)
}

fn counter_line(block: u32) -> String {
    format!(
        "  %lampas.counter.{block} = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 {}, i32 undef, i32 undef, i32 1)",
        block.saturating_mul(4)
    )
}

fn instrument_module(
    mut module: ModuleText,
    entry: EntryPoint,
    stage: TraceStage,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    let (major, minor) = module.shader_model();
    let library = module.is_library();
    let entry_node = entry.node;
    let entry_symbol = entry.symbol;
    let debug = module.debug_resolver();
    let resource_node = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let resource = module.add_trace_uav(resource_node, reserved_uav_slots, library)?;
    module.ensure_stage_flags(entry_node, stage)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle_lines = module.handle_access(&resource, binding, library)?;

    let start = module
        .body
        .iter()
        .position(|line| {
            line.starts_with("define ")
                && function_definition_symbol(line).is_some_and(|name| name == entry_symbol)
        })
        .ok_or_else(|| {
            Error::DxilUnsupported(format!("entry function @{entry_symbol} has no definition"))
        })?;
    if !module.body[start].starts_with("define void ") {
        return Err(Error::DxilUnsupported(
            "DXIL entry function must return void".to_owned(),
        ));
    }
    let end = module.body[start + 1..]
        .iter()
        .position(|line| line.trim() == "}")
        .map(|offset| start + 1 + offset)
        .ok_or(Error::DxilMalformed("unterminated function definition"))?;
    let original: Vec<String> = module.body[start + 1..end].to_vec();
    let mut allocas = Vec::new();
    let mut code = Vec::new();
    for line in original {
        let trimmed = line.trim_start();
        if trimmed.starts_with('%')
            && trimmed
                .split_once(" = ")
                .is_some_and(|(_, rest)| rest.starts_with("alloca "))
        {
            allocas.push(line);
        } else {
            code.push(line);
        }
    }

    let mut block_starts = vec![0usize];
    for (index, line) in code.iter().enumerate().skip(1) {
        if label_line(line) {
            block_starts.push(index);
        }
    }
    let mut plan = Plan::default();
    let mut insertions = std::collections::BTreeMap::new();
    for (block_index, start) in block_starts.iter().enumerate() {
        let end = block_starts
            .get(block_index + 1)
            .copied()
            .unwrap_or(code.len());
        let mut position = *start;
        if position < end && label_line(&code[position]) {
            position += 1;
        }
        while position < end && is_phi(&code[position]) {
            position += 1;
        }
        let instructions: Vec<(String, Option<crate::debug::SourceLocation>)> = code[*start..end]
            .iter()
            .filter(|line| instruction_line(line))
            .map(|line| (line.trim().to_owned(), debug.location(line)))
            .collect();
        if instructions.is_empty() {
            continue;
        }
        let block = plan.append_located_block(instructions);
        insertions.insert(position, block);
    }
    if !plan.blocks.is_empty() {
        module.ensure_declaration(
            "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
            "nounwind",
        );
    }
    let mut body = allocas;
    body.extend(handle_lines);
    for (index, line) in code.into_iter().enumerate() {
        if let Some(block) = insertions.get(&index) {
            body.push(counter_line(*block));
        }
        body.push(line);
    }
    super::text::renumber_body(&mut body);
    module.body.splice(start + 1..end, body);
    let buffer_bytes = plan.buffer_bytes();
    let ir = module.finish();
    Ok(Instrumented {
        ir,
        plan,
        uav_slot: resource.slot,
        buffer_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::super::text::split_top_level;
    use super::*;

    const COMPUTE_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.RWByteAddressBuffer = type { i32 }

define void @main() {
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
    fn instruments_dxil_basic_blocks_and_instruction_listing() {
        let result = instrument(COMPUTE_IR, 0).expect("instrumented");
        assert_eq!(result.uav_slot, 7);
        assert_eq!(result.plan.blocks.len(), 4);
        assert_eq!(result.plan.instructions.len(), 11);
        assert!(
            result
                .ir
                .contains("%lampas.counter.0 = call i32 @dx.op.atomicBinOp.i32")
        );
        assert!(
            result
                .ir
                .contains("%lampas.counter.3 = call i32 @dx.op.atomicBinOp.i32")
        );
        assert!(
            result
                .ir
                .contains("@dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)")
        );
        assert_eq!(result.buffer_bytes, 16);
        let phi_block = result
            .plan
            .blocks
            .iter()
            .find(|block| block.index == 3)
            .expect("merge block");
        assert_eq!(phi_block.first_instruction, 8);
        assert_eq!(result.plan.instructions[8].text, "%10 = add i32 %9, 3");
    }

    #[test]
    fn rejects_ir_without_target_section() {
        assert!(matches!(
            instrument("define void @main() {\n  ret void\n}\n", 0),
            Err(Error::DxilMalformed(_))
        ));
    }

    #[test]
    fn parses_helper_functions() {
        assert_eq!(split_top_level("i32 1, !{!2, !3}").len(), 2);
        assert!(is_phi("%9 = phi i32 [ %5, %4 ], [ %7, %6 ]"));
    }
}
