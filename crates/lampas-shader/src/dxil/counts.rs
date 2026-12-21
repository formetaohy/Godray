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
