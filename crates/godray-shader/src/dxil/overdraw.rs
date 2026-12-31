use super::module_start;
use crate::error::{Error, Result};
use crate::trace::TraceStage;

use super::text::{EntryPoint, ModuleText, UavRanges, function_definition_symbol};

pub struct Instrumented {
    pub ir: String,
    pub uav_slot: u32,
    pub buffer_bytes: u64,
}

pub fn instrument_log(
    ir: &str,
    width: u32,
    height: u32,
    reserved_uav_slots: &UavRanges,
    capacity: u32,
    tag: u32,
    position_row: Option<u32>,
) -> Result<Instrumented> {
    instrument_shader(
        ir,
        width,
        height,
        reserved_uav_slots,
        capacity,
        tag,
        position_row,
    )
}

fn instrument_shader(
    ir: &str,
    width: u32,
    height: u32,
    reserved_uav_slots: &UavRanges,
    capacity: u32,
    tag: u32,
    position_row: Option<u32>,
) -> Result<Instrumented> {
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
    if stage != TraceStage::Fragment {
        return Err(Error::DxilUnsupported(
            "overdraw instrumentation requires a pixel shader".to_owned(),
        ));
    }
    instrument_module(
        module,
        entry,
        reserved_uav_slots,
        width,
        height,
        capacity,
        tag,
        position_row,
    )
}

const EMPTY_PIXEL_SHADER_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @main() {
  ret void
}

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.entryPoints = !{!4}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{i32 1, i32 9}
!3 = !{!"ps", i32 6, i32 0}
!4 = !{void ()* @main, !"main", null, null, null}
"#;

pub fn instrument_log_empty(
    width: u32,
    height: u32,
    reserved_uav_slots: &UavRanges,
    capacity: u32,
    tag: u32,
    position_row: Option<u32>,
) -> Result<Instrumented> {
    instrument_shader(
        EMPTY_PIXEL_SHADER_IR,
        width,
        height,
        reserved_uav_slots,
        capacity,
        tag,
        position_row,
    )
}

pub fn instrument_log_library(
    ir: &str,
    export: &str,
    stage: TraceStage,
    width: u32,
    height: u32,
    reserved_uav_slots: &UavRanges,
    capacity: u32,
    tag: u32,
    position_row: Option<u32>,
) -> Result<Instrumented> {
    if stage != TraceStage::Fragment {
        return Err(Error::DxilUnsupported(
            "overdraw instrumentation requires a pixel shader".to_owned(),
        ));
    }
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module.library_entry(export, stage)?;
    instrument_module(
        module,
        entry,
        reserved_uav_slots,
        width,
        height,
        capacity,
        tag,
        position_row,
    )
}

fn instrument_module(
    mut module: ModuleText,
    entry: EntryPoint,
    reserved_uav_slots: &UavRanges,
    width: u32,
    height: u32,
    capacity: u32,
    tag: u32,
    position_row: Option<u32>,
) -> Result<Instrumented> {
    crate::overdraw::buffer_bytes(width, height)?;
    let buffer_bytes = crate::overdraw::log_buffer_bytes(capacity)?;
    let (major, minor) = module.shader_model();
    let library = module.is_library();
    let entry_node = entry.node;
    let entry_symbol = entry.symbol;
    let resource = module.add_trace_uav(entry_node, reserved_uav_slots, library)?;
    module.ensure_stage_flags(entry_node, TraceStage::Fragment)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%dx.types.ResRet.i32 = type { i32, i32, i32, i32, i32 }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle_lines = module.handle_access(&resource, binding, library)?;
    module.ensure_declaration(
        "declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32)",
        "nounwind readnone",
    );
    module.ensure_declaration(
        "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
        "nounwind",
    );
    module.ensure_declaration(
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );
    let position_signature = module.ensure_signature_element_at(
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
            "i32 {row}",
            "i8 0",
            "!{usage}",
        ],
        3,
        position_row,
    )?;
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
            "DXIL pixel shader must return void".to_owned(),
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
    let mut body = allocas;
    body.extend(handle_lines);
    body.push(format!(
        "  %ob.px = call float @dx.op.loadInput.f32(i32 4, i32 {position_signature}, i32 0, i8 0, i32 undef)"
    ));
    body.push(format!(
        "  %ob.py = call float @dx.op.loadInput.f32(i32 4, i32 {position_signature}, i32 0, i8 1, i32 undef)"
    ));
    body.push("  %ob.ux = fptoui float %ob.px to i32".to_owned());
    body.push("  %ob.uy = fptoui float %ob.py to i32".to_owned());
    body.push(format!("  %ob.mx = urem i32 %ob.ux, {width}"));
    body.push(format!("  %ob.my = urem i32 %ob.uy, {height}"));
    body.push(format!("  %ob.row = mul i32 %ob.my, {width}"));
    body.push("  %ob.index = add i32 %ob.row, %ob.mx".to_owned());
    {
        let last = capacity.saturating_sub(1);
        body.push(
            "  %ob.slot = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 0, i32 undef, i32 undef, i32 1)"
                .to_owned(),
        );
        body.push(format!("  %ob.fits = icmp ult i32 %ob.slot, {capacity}"));
        body.push(format!(
            "  %ob.selected = select i1 %ob.fits, i32 %ob.slot, i32 {last}"
        ));
        body.push("  %ob.record = shl i32 %ob.selected, 3".to_owned());
        body.push(format!(
            "  %ob.address = add i32 %ob.record, {}",
            crate::overdraw::LOG_HEADER_BYTES
        ));
        body.push(
            "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %ob.address, i32 undef, i32 %ob.index, i32 undef, i32 undef, i32 undef, i8 1)"
                .to_owned(),
        );
        body.push("  %ob.tag = add i32 %ob.address, 4".to_owned());
        body.push(format!(
            "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %ob.tag, i32 undef, i32 {}, i32 undef, i32 undef, i32 undef, i8 1)",
            tag as i32
        ));
    }
    body.extend(code);
    super::text::renumber_body(&mut body);
    module.body.splice(start + 1..end, body);
    let ir = module.finish();
    Ok(Instrumented {
        ir,
        uav_slot: resource.slot,
        buffer_bytes,
    })
}
