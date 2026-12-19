use std::collections::{BTreeMap, BTreeSet};

use crate::error::{Error, Result};
use crate::message::{
    HEADER_BYTES, MAX_CAPACITY, MessageArgument, MessageSite, PREFIX_WORDS, RECORD_BYTES,
    RECORD_WORDS,
};
use crate::printf::{self, ParsedSpecifier};
use crate::trace::{ScalarKind, TraceStage};

use super::text::{EntryPoint, ModuleText, function_definition_symbol, split_top_level};

const MAGIC: u32 = 0x4C4D5347;
const FORMAT_WORDS: usize = 15;
const MAX_FIELD: usize = 4096;
const PREFIX: &str = "%lampas.msg";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub ir: String,
    pub sites: Vec<MessageSite>,
    pub uav_slot: u32,
    pub capacity: u32,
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

fn parse_format(format: &str) -> Result<Vec<MessageArgument>> {
    let bytes = format.as_bytes();
    let mut arguments = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        index += 1;
        if bytes.get(index) == Some(&b'%') {
            index += 1;
            continue;
        }
        match printf::parse_specifier(bytes, index, MAX_FIELD) {
            ParsedSpecifier::Valid {
                end,
                spec,
                exceeded_limit,
            } => {
                if exceeded_limit {
                    return Err(Error::MessageFormat(
                        "format field is above the supported limit".to_owned(),
                    ));
                }
                if spec.components != 1 {
                    return Err(Error::MessageUnsupported(
                        "vector format specifiers are not supported for DXIL shader messages"
                            .to_owned(),
                    ));
                }
                if spec.size != 4 {
                    return Err(Error::MessageUnsupported(format!(
                        "format specifier size {} is not supported for DXIL shader messages",
                        spec.size
                    )));
                }
                let kind = if spec.conversion.is_float() {
                    ScalarKind::Float32
                } else if spec.conversion.is_signed() {
                    ScalarKind::Int32
                } else {
                    ScalarKind::Uint32
                };
                arguments.push(MessageArgument {
                    kind,
                    components: 1,
                });
                index = end;
            }
            ParsedSpecifier::Incomplete { .. } => {
                return Err(Error::MessageFormat(
                    "format string ends inside a specifier".to_owned(),
                ));
            }
            ParsedSpecifier::Unsupported { .. } => {
                return Err(Error::MessageFormat(
                    "unsupported format specifier".to_owned(),
                ));
            }
        }
    }
    Ok(arguments)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WaveOperand {
    Literal(u32),
    Value(String),
}

#[derive(Clone, Debug)]
struct WaveCall {
    operand: WaveOperand,
}

fn parse_wave_call(line: &str) -> Result<Option<WaveCall>> {
    let code = line.split(';').next().unwrap_or(line).trim_end();
    let code = crate::debug::strip_debug_attachment(code);
    let code = code.trim_end();
    let call = if let Some((_, rhs)) = code.split_once(" = ") {
        rhs.trim_start()
    } else {
        code.trim_start()
    };
    let call = call.strip_prefix("tail ").unwrap_or(call);
    if !call.starts_with("call i32 @dx.op.waveReadLaneFirst.i32(") {
        return Ok(None);
    }
    let open = call.find('(').ok_or(Error::DxilMalformed(
        "shader message marker call is truncated",
    ))?;
    let close = call.rfind(')').ok_or(Error::DxilMalformed(
        "shader message marker call is truncated",
    ))?;
    if close != call.len() - 1 {
        return Err(Error::MessageUnsupported(
            "shader message marker has an unexpected call suffix".to_owned(),
        ));
    }
    let arguments = split_top_level(&call[open + 1..close]);
    if arguments.len() != 2 {
        return Err(Error::MessageUnsupported(
            "shader message marker has an unexpected call shape".to_owned(),
        ));
    }
    let operand = arguments[1].trim();
    let operand = operand.strip_prefix("i32 ").ok_or_else(|| {
        Error::MessageUnsupported("shader message marker operand is not i32".to_owned())
    })?;
    let operand = operand.trim();
    let operand = if let Some(name) = operand.strip_prefix('%') {
        let name = name
            .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ')')
            .next()
            .unwrap_or("");
        if name.is_empty() {
            return Err(Error::MessageFormat(
                "shader message value reference has no name".to_owned(),
            ));
        }
        WaveOperand::Value(format!("%{name}"))
    } else {
        let raw = operand.parse::<i64>().map_err(|_| {
            Error::MessageFormat(format!(
                "shader message value operand {operand:?} is not a constant or SSA value"
            ))
        })?;
        WaveOperand::Literal((raw as i32) as u32)
    };
    Ok(Some(WaveCall { operand }))
}

fn is_terminator(trimmed: &str) -> bool {
    trimmed.starts_with("br ")
        || trimmed.starts_with("switch ")
        || trimmed.starts_with("unreachable")
        || trimmed == "ret"
        || trimmed.starts_with("ret ")
        || trimmed.starts_with("resume ")
        || trimmed.starts_with("cleanupret ")
        || trimmed.starts_with("catchret ")
}

fn is_label(trimmed: &str) -> bool {
    trimmed.starts_with("; <label>:") || (trimmed.ends_with(':') && !trimmed.contains(' '))
}

struct RawSite {
    site: MessageSite,
    args: Vec<String>,
    removed: BTreeSet<usize>,
    insert_after: usize,
}

fn collect_sites(
    body: &[String],
    stage: TraceStage,
    site_base: u32,
    debug: &super::text::DxilDebug,
) -> Result<Vec<RawSite>> {
    let mut sites = Vec::new();
    let mut index = 0usize;
    while index < body.len() {
        let Some(call) = parse_wave_call(&body[index])? else {
            index += 1;
            continue;
        };
        if call.operand != WaveOperand::Literal(MAGIC) {
            index += 1;
            continue;
        }
        let mut format_indices = vec![index];
        let mut cursor = index + 1;
        while format_indices.len() < 1 + FORMAT_WORDS {
            if cursor >= body.len() {
                return Err(Error::MessageFormat(
                    "shader message marker is truncated".to_owned(),
                ));
            }
            let trimmed = body[cursor].trim_start();
            if is_label(trimmed) || is_terminator(trimmed) {
                return Err(Error::MessageFormat(
                    "shader message marker format is truncated".to_owned(),
                ));
            }
            if let Some(next) = parse_wave_call(&body[cursor])? {
                if next.operand == WaveOperand::Literal(MAGIC) {
                    return Err(Error::MessageFormat(
                        "shader message marker format is truncated".to_owned(),
                    ));
                }
                format_indices.push(cursor);
            }
            cursor += 1;
        }
        let mut words = Vec::with_capacity(1 + FORMAT_WORDS);
        for wave_index in &format_indices {
            let wave = parse_wave_call(&body[*wave_index])?
                .ok_or(Error::DxilMalformed("shader message marker disappeared"))?;
            let WaveOperand::Literal(word) = wave.operand else {
                return Err(Error::MessageUnsupported(
                    "shader message format must be compile-time constant".to_owned(),
                ));
            };
            words.push(word);
        }
        if words[0] != MAGIC {
            return Err(Error::DxilMalformed("shader message marker magic mismatch"));
        }
        let mut bytes = Vec::with_capacity(FORMAT_WORDS * 4);
        for word in &words[1..] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        let end = bytes.iter().position(|byte| *byte == 0).ok_or_else(|| {
            Error::MessageFormat("shader message format is not nul terminated".to_owned())
        })?;
        bytes.truncate(end);
        let format = String::from_utf8(bytes)
            .map_err(|_| Error::MessageFormat("shader message format is not UTF-8".to_owned()))?;
        let arguments = parse_format(&format)?;
        let argument_words: u32 = arguments.iter().map(|argument| argument.words()).sum();
        if PREFIX_WORDS + argument_words > RECORD_WORDS {
            return Err(Error::MessageUnsupported(format!(
                "shader message has {} payload words, above the {RECORD_WORDS} word record limit",
                PREFIX_WORDS + argument_words
            )));
        }
        let mut value_indices = Vec::with_capacity(argument_words as usize);
        cursor = *format_indices.last().expect("format marker has words") + 1;
        while value_indices.len() < argument_words as usize {
            if cursor >= body.len() {
                return Err(Error::MessageFormat(format!(
                    "shader message format declares {} argument(s) but the marker is truncated",
                    argument_words
                )));
            }
            let trimmed = body[cursor].trim_start();
            if is_label(trimmed) || is_terminator(trimmed) {
                return Err(Error::MessageFormat(format!(
                    "shader message format declares {} argument(s) but the marker ends early",
                    argument_words
                )));
            }
            if let Some(next) = parse_wave_call(&body[cursor])? {
                if next.operand == WaveOperand::Literal(MAGIC) {
                    return Err(Error::MessageFormat(format!(
                        "shader message format declares {} argument(s) but the marker ends early",
                        argument_words
                    )));
                }
                value_indices.push((cursor, next.operand));
            }
            cursor += 1;
        }
        let mut args = Vec::with_capacity(value_indices.len());
        for (_, operand) in &value_indices {
            match operand {
                WaveOperand::Literal(word) => args.push((*word as i32).to_string()),
                WaveOperand::Value(name) => args.push(name.clone()),
            }
        }
        let site_id = site_base
            .checked_add(sites.len() as u32)
            .ok_or(Error::MessageFormat(
                "shader message site id overflow".to_owned(),
            ))?;
        let source = std::iter::once(&body[index])
            .chain(format_indices.iter().map(|marker| &body[*marker]))
            .find_map(|line| debug.location(line));
        let mut removed: BTreeSet<usize> = format_indices.into_iter().collect();
        removed.extend(value_indices.iter().map(|(index, _)| *index));
        let insert_after = removed
            .iter()
            .next_back()
            .copied()
            .ok_or(Error::DxilMalformed("shader message marker has no lines"))?;
        sites.push(RawSite {
            site: MessageSite {
                site: site_id,
                stage: stage.shader_stage(),
                format,
                arguments,
                source,
            },
            args,
            removed,
            insert_after,
        });
        index = insert_after + 1;
    }
    Ok(sites)
}

fn is_alloca_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with('%')
        && trimmed
            .split_once(" = ")
            .is_some_and(|(_, rest)| rest.starts_with("alloca "))
}

fn ensure_i32_declaration(module: &mut ModuleText, prototype: &str, attributes: &str) {
    module.ensure_declaration(prototype, attributes);
}

fn invocation(
    module: &mut ModuleText,
    entry_node: u32,
    stage: TraceStage,
) -> Result<(Vec<String>, [String; 4])> {
    let mut lines = Vec::new();
    let words = match stage {
        TraceStage::Vertex => {
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32)",
                "nounwind readnone",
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
            lines.push(format!(
                "  {PREFIX}.vid = call i32 @dx.op.loadInput.i32(i32 4, i32 {vertex_sig}, i32 0, i8 0, i32 undef)"
            ));
            lines.push(format!(
                "  {PREFIX}.iid = call i32 @dx.op.loadInput.i32(i32 4, i32 {instance_sig}, i32 0, i8 0, i32 undef)"
            ));
            [
                format!("{PREFIX}.vid"),
                format!("{PREFIX}.iid"),
                "0".to_owned(),
                "0".to_owned(),
            ]
        }
        TraceStage::TessellationControl => {
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.primitiveID.i32(i32)",
                "nounwind readnone",
            );
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.outputControlPointID.i32(i32)",
                "nounwind readnone",
            );
            lines.push(format!(
                "  {PREFIX}.pid = call i32 @dx.op.primitiveID.i32(i32 108)"
            ));
            lines.push(format!(
                "  {PREFIX}.cid = call i32 @dx.op.outputControlPointID.i32(i32 107)"
            ));
            [
                format!("{PREFIX}.pid"),
                format!("{PREFIX}.cid"),
                "0".to_owned(),
                "0".to_owned(),
            ]
        }
        TraceStage::TessellationEvaluation => {
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.primitiveID.i32(i32)",
                "nounwind readnone",
            );
            ensure_i32_declaration(
                module,
                "declare float @dx.op.domainLocation.f32(i32, i8)",
                "nounwind readnone",
            );
            lines.push(format!(
                "  {PREFIX}.pid = call i32 @dx.op.primitiveID.i32(i32 108)"
            ));
            let mut coord = Vec::new();
            for component in 0..3u32 {
                lines.push(format!(
                    "  {PREFIX}.d{component} = call float @dx.op.domainLocation.f32(i32 105, i8 {component})"
                ));
                lines.push(format!(
                    "  {PREFIX}.db{component} = bitcast float {PREFIX}.d{component} to i32"
                ));
                coord.push(format!("{PREFIX}.db{component}"));
            }
            [
                format!("{PREFIX}.pid"),
                coord[0].clone(),
                coord[1].clone(),
                coord[2].clone(),
            ]
        }
        TraceStage::Geometry => {
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.primitiveID.i32(i32)",
                "nounwind readnone",
            );
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.gsInstanceID.i32(i32)",
                "nounwind readnone",
            );
            lines.push(format!(
                "  {PREFIX}.pid = call i32 @dx.op.primitiveID.i32(i32 108)"
            ));
            lines.push(format!(
                "  {PREFIX}.gid = call i32 @dx.op.gsInstanceID.i32(i32 100)"
            ));
            [
                format!("{PREFIX}.pid"),
                format!("{PREFIX}.gid"),
                "0".to_owned(),
                "0".to_owned(),
            ]
        }
        TraceStage::Fragment => {
            ensure_i32_declaration(
                module,
                "declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32)",
                "nounwind readnone",
            );
            let sig = module.ensure_signature_element(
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
                "  {PREFIX}.px = call float @dx.op.loadInput.f32(i32 4, i32 {sig}, i32 0, i8 0, i32 undef)"
            ));
            lines.push(format!(
                "  {PREFIX}.py = call float @dx.op.loadInput.f32(i32 4, i32 {sig}, i32 0, i8 1, i32 undef)"
            ));
            lines.push(format!("  {PREFIX}.pxb = bitcast float {PREFIX}.px to i32"));
            lines.push(format!("  {PREFIX}.pyb = bitcast float {PREFIX}.py to i32"));
            [
                format!("{PREFIX}.pxb"),
                format!("{PREFIX}.pyb"),
                "0".to_owned(),
                "0".to_owned(),
            ]
        }
        TraceStage::Compute | TraceStage::Task | TraceStage::Mesh => {
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.threadId.i32(i32, i32)",
                "nounwind readnone",
            );
            for component in 0..3u32 {
                lines.push(format!(
                    "  {PREFIX}.tid{component} = call i32 @dx.op.threadId.i32(i32 93, i32 {component})"
                ));
            }
            [
                format!("{PREFIX}.tid0"),
                format!("{PREFIX}.tid1"),
                format!("{PREFIX}.tid2"),
                "0".to_owned(),
            ]
        }
        TraceStage::RayGeneration
        | TraceStage::Intersection
        | TraceStage::AnyHit
        | TraceStage::ClosestHit
        | TraceStage::Miss
        | TraceStage::Callable => {
            ensure_i32_declaration(
                module,
                "declare i32 @dx.op.dispatchRaysIndex.i32(i32, i8)",
                "nounwind readnone",
            );
            for component in 0..3u32 {
                lines.push(format!(
                    "  {PREFIX}.rid{component} = call i32 @dx.op.dispatchRaysIndex.i32(i32 145, i8 {component})"
                ));
            }
            [
                format!("{PREFIX}.rid0"),
                format!("{PREFIX}.rid1"),
                format!("{PREFIX}.rid2"),
                "0".to_owned(),
            ]
        }
        other => {
            return Err(Error::DxilUnsupported(format!(
                "stage {} cannot carry DXIL shader messages",
                other.name()
            )));
        }
    };
    Ok((lines, words))
}

fn emit_site(
    lines: &mut Vec<String>,
    site: &MessageSite,
    args: &[String],
    invocation: &[String; 4],
    capacity: u32,
) {
    let name = format!("{PREFIX}.{}", site.site);
    lines.push(format!(
        "  {name}.slot = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 0, i32 undef, i32 undef, i32 1)"
    ));
    lines.push(format!(
        "  {name}.cmp = icmp ult i32 {name}.slot, {capacity}"
    ));
    lines.push(format!(
        "  {name}.idx = select i1 {name}.cmp, i32 {name}.slot, i32 {capacity}"
    ));
    lines.push(format!(
        "  {name}.base = shl i32 {name}.idx, {}",
        RECORD_BYTES.trailing_zeros()
    ));
    let mut words = Vec::with_capacity(PREFIX_WORDS as usize + args.len());
    words.push(site.site.to_string());
    words.extend(invocation.iter().cloned());
    words.extend(args.iter().cloned());
    for (index, value) in words.iter().enumerate() {
        let offset = HEADER_BYTES + (index as u32) * 4;
        lines.push(format!("  {name}.a{index} = add i32 {name}.base, {offset}"));
        lines.push(format!(
            "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 {name}.a{index}, i32 undef, i32 {value}, i32 undef, i32 undef, i32 undef, i8 1)"
        ));
    }
}

fn instrument_module(
    mut module: ModuleText,
    entry: EntryPoint,
    stage: TraceStage,
    site_base: u32,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Option<Instrumented>> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::MessageCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let start = module
        .body
        .iter()
        .position(|line| {
            line.starts_with("define ")
                && function_definition_symbol(line).is_some_and(|name| name == entry.symbol)
        })
        .ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "entry function @{} has no definition",
                entry.symbol
            ))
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
    let original = module.body[start + 1..end].to_vec();
    let debug = module.debug_resolver();
    let raw_sites = collect_sites(&original, stage, site_base, &debug)?;
    if raw_sites.is_empty() {
        return Ok(None);
    }
    let library = module.is_library();
    let resource = module.add_trace_uav(entry.node, reserved_uav_slots, library)?;
    module.ensure_stage_flags(entry.node, stage)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    ensure_i32_declaration(
        &mut module,
        "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
        "nounwind",
    );
    ensure_i32_declaration(
        &mut module,
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle_lines = module.handle_access(&resource, binding, library)?;
    let (invocation_lines, invocation_words) = invocation(&mut module, entry.node, stage)?;
    let mut generated: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for raw in &raw_sites {
        let mut lines = Vec::new();
        emit_site(
            &mut lines,
            &raw.site,
            &raw.args,
            &invocation_words,
            capacity,
        );
        generated.insert(raw.insert_after, lines);
    }
    let removed: BTreeSet<usize> = raw_sites
        .iter()
        .flat_map(|raw| raw.removed.iter().copied())
        .collect();
    let mut hoisted_allocas = Vec::new();
    let mut body = Vec::new();
    for (index, line) in original.iter().enumerate() {
        if is_alloca_line(line) && !removed.contains(&index) {
            hoisted_allocas.push(line.clone());
        } else if !removed.contains(&index) {
            body.push(line.clone());
        }
        if let Some(lines) = generated.get(&index) {
            body.extend(lines.iter().cloned());
        }
    }
    let mut rewritten = hoisted_allocas;
    rewritten.extend(handle_lines);
    rewritten.extend(invocation_lines);
    rewritten.extend(body);
    super::text::renumber_body(&mut rewritten);
    let start = module
        .body
        .iter()
        .position(|line| {
            line.starts_with("define ")
                && function_definition_symbol(line).is_some_and(|name| name == entry.symbol)
        })
        .ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "entry function @{} has no definition",
                entry.symbol
            ))
        })?;
    let end = module.body[start + 1..]
        .iter()
        .position(|line| line.trim() == "}")
        .map(|offset| start + 1 + offset)
        .ok_or(Error::DxilMalformed("unterminated function definition"))?;
    module.body.splice(start + 1..end, rewritten);
    let has_wave_calls = module.body.iter().any(|line| {
        !line.trim_start().starts_with("declare ")
            && (line.contains("@dx.op.wave") || line.contains("@dx.op.quad"))
    });
    if !has_wave_calls {
        module.clear_entry_flags(1 << 19)?;
        module.body.retain(|line| {
            !line
                .trim_start()
                .starts_with("declare i32 @dx.op.waveReadLaneFirst.i32(")
        });
    }
    let sites = raw_sites.into_iter().map(|raw| raw.site).collect();
    let buffer_bytes =
        u64::from(HEADER_BYTES) + u64::from(capacity.saturating_add(1)) * u64::from(RECORD_BYTES);
    let ir = module.finish();
    Ok(Some(Instrumented {
        ir,
        sites,
        uav_slot: resource.slot,
        capacity,
        buffer_bytes,
    }))
}

fn check_stage(module: &ModuleText, entry: &EntryPoint, stage: TraceStage) -> Result<()> {
    if let Some(actual) = module.entry_stage(entry)?
        && actual != stage
    {
        return Err(Error::DxilUnsupported(format!(
            "shader is a {} shader, not {}",
            actual.name(),
            stage.name()
        )));
    }
    Ok(())
}

pub fn instrument(
    ir: &str,
    stage: TraceStage,
    site_base: u32,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Option<Instrumented>> {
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
    check_stage(&module, &entry, stage)?;
    instrument_module(
        module,
        entry,
        stage,
        site_base,
        capacity,
        reserved_uav_slots,
    )
}

pub fn instrument_library(
    ir: &str,
    export: &str,
    stage: TraceStage,
    site_base: u32,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Option<Instrumented>> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module.library_entry(export, stage)?;
    instrument_module(
        module,
        entry,
        stage,
        site_base,
        capacity,
        reserved_uav_slots,
    )
}
