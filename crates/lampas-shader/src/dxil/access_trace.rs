use std::collections::{BTreeSet, HashMap};

use crate::access::{BindingAccess, BindingClass};
use crate::access_trace::{
    HEADER_BYTES, KIND_BINDING, KIND_HEAP, MAX_CAPACITY, RECORD_BYTES, access_flags, class_code,
    stage_code,
};
use crate::error::{Error, Result};
use crate::trace::TraceStage;

use super::access::{
    class_of, global_range, intrinsic_access, mentions_op, operand_value, parse_resource_globals,
    parse_resources,
};
use super::text::{EntryPoint, ModuleText, function_definition_symbol, split_top_level};

const PREFIX: &str = "%lampas.at";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub ir: String,
    pub uav_slot: u32,
    pub buffer_bytes: u64,
    pub sites: usize,
    pub unresolved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum IndexExpr {
    Value(String),
    Literal(u32),
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Binding {
        class: BindingClass,
        space: u32,
        base: u32,
        index: IndexExpr,
    },
    Heap {
        index: IndexExpr,
    },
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

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            continue;
        }
        if ch == '"' {
            quoted = true;
        } else if ch == ';' {
            return &line[..index];
        }
    }
    line
}

pub(crate) fn dx_op_call(line: &str) -> Option<(String, Vec<String>)> {
    let code = strip_comment(line);
    let callee_start = code.find("dx.op.")?;
    let after = &code[callee_start + "dx.op.".len()..];
    let open = after.find('(')?;
    let full_name = after[..open].trim_end_matches('"');
    let base = full_name
        .split('.')
        .next()
        .unwrap_or(full_name)
        .trim_matches('"')
        .to_owned();
    let rest = &after[open + 1..];
    let close = rest.rfind(')')?;
    Some((base, split_top_level(&rest[..close])))
}

fn typed_operand<'a>(arg: &'a str, expected: &str) -> Option<&'a str> {
    let rest = arg.trim().strip_prefix(expected)?;
    rest.chars()
        .next()
        .filter(|ch| ch.is_whitespace())
        .map(|_| rest.trim())
}

fn handle_value(arg: &str) -> Option<&str> {
    let value = typed_operand(arg, "%dx.types.Handle")?;
    value.starts_with('%').then_some(value)
}

fn parse_int(text: &str) -> Option<i64> {
    text.trim().parse::<i64>().ok()
}

fn parse_index(arg: &str) -> IndexExpr {
    let Some(value) = typed_operand(arg, "i32") else {
        return IndexExpr::Unsupported;
    };
    if let Some(id) = value.strip_prefix('%') {
        if !id.is_empty() {
            return IndexExpr::Value(format!("%{id}"));
        }
        return IndexExpr::Unsupported;
    }
    parse_int(value)
        .map(|value| IndexExpr::Literal(value as i32 as u32))
        .unwrap_or(IndexExpr::Unsupported)
}

fn parse_res_bind(arg: &str) -> Option<(u32, u32, u32, u8)> {
    let rest = typed_operand(arg, "%dx.types.ResBind")?;
    if rest.trim().ends_with("zeroinitializer") {
        return Some((0, 0, 0, 0));
    }
    let open = rest.find('{')?;
    let close = rest.rfind('}')?;
    let fields = split_top_level(&rest[open + 1..close]);
    if fields.len() < 4 {
        return None;
    }
    let lower = parse_int(fields[0].split_whitespace().last()?)? as i32 as u32;
    let upper = parse_int(fields[1].split_whitespace().last()?)? as i32 as u32;
    let space = parse_int(fields[2].split_whitespace().last()?)? as u32;
    let class = parse_int(fields[3].split_whitespace().last()?)? as u8;
    Some((lower, upper, space, class))
}

fn assignment(line: &str) -> Option<(String, &str)> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('%') {
        return None;
    }
    let (result, rhs) = trimmed.split_once(" = ")?;
    Some((result.trim().to_owned(), rhs.trim()))
}

fn add_origins(
    map: &mut HashMap<String, BTreeSet<Origin>>,
    id: &str,
    incoming: impl IntoIterator<Item = Origin>,
) -> bool {
    let entry = map.entry(id.to_owned()).or_default();
    let before = entry.len();
    entry.extend(incoming);
    entry.len() != before
}

fn origins_of(map: &HashMap<String, BTreeSet<Origin>>, id: &str) -> Vec<Origin> {
    map.get(id)
        .map(|entries| entries.iter().cloned().collect())
        .unwrap_or_default()
}

fn handle_values_in(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut offset = 0usize;
    let needle = "%dx.types.Handle ";
    while let Some(found) = text[offset..].find(needle) {
        let start = offset + found + needle.len();
        let rest = &text[start..];
        if rest.starts_with('%') {
            let end = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '$')))
                .unwrap_or(rest.len());
            if end > 0 {
                values.push(rest[..end].to_owned());
            }
        }
        offset = start;
    }
    values
}

fn handle_type_occurs(line: &str) -> bool {
    line.contains("%dx.types.Handle ")
}

fn phi_handle_values(rhs: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = rhs;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            break;
        };
        let mut fields = after[..close].split(',');
        if let Some(first) = fields.next() {
            let value = first.trim();
            if value.starts_with('%') {
                values.push(value.to_owned());
            }
        }
        rest = &after[close + 1..];
    }
    values
}

fn parse_origin(
    line: &str,
    rhs: &str,
    resources: &HashMap<(u8, u32), super::access::Range>,
) -> Option<Origin> {
    if mentions_op(rhs, "createHandleFromBinding") {
        let (_, args) = dx_op_call(line)?;
        let (lower, _upper, space, class_code_value) = parse_res_bind(args.get(1)?)?;
        let class = class_of(class_code_value);
        if class_code_value == 3 {
            return None;
        }
        let index = parse_index(args.get(2)?);
        return Some(Origin::Binding {
            class,
            space,
            base: lower,
            index,
        });
    }
    if mentions_op(rhs, "createHandle") {
        let (_, args) = dx_op_call(line)?;
        let class_code_value = parse_int(typed_operand(args.get(1)?, "i8")?)?;
        if !(0..=255).contains(&class_code_value) {
            return None;
        }
        let class_code_value = class_code_value as u8;
        if class_code_value == 3 {
            return None;
        }
        let range_id = parse_int(typed_operand(args.get(2)?, "i32")?)?;
        let range = *resources.get(&(class_code_value, range_id as u32))?;
        let index = parse_index(args.get(3)?);
        return Some(Origin::Binding {
            class: range.class,
            space: range.space,
            base: range.lower,
            index,
        });
    }
    if mentions_op(rhs, "createHandleFromHeap") {
        let (_, args) = dx_op_call(line)?;
        let sampler = typed_operand(args.get(2)?, "i1")?;
        if sampler == "true" {
            return None;
        }
        let index = parse_index(args.get(1)?);
        return Some(Origin::Heap { index });
    }
    None
}

fn compute_origins(
    body: &[String],
    resources: &HashMap<(u8, u32), super::access::Range>,
    globals: &HashMap<String, super::access::Range>,
) -> (HashMap<String, BTreeSet<Origin>>, bool) {
    let mut origins: HashMap<String, BTreeSet<Origin>> = HashMap::new();
    let mut pointers: HashMap<String, BTreeSet<Origin>> = HashMap::new();
    let mut unresolved = false;
    for _ in 0..32 {
        let mut changed = false;
        for line in body {
            let code = strip_comment(line).trim();
            if code.is_empty() || code.starts_with(';') {
                continue;
            }
            if let Some((result, rhs)) = assignment(code) {
                if mentions_op(rhs, "createHandleFromBinding")
                    || mentions_op(rhs, "createHandle")
                    || mentions_op(rhs, "createHandleFromHeap")
                {
                    if let Some(origin) = parse_origin(code, rhs, resources) {
                        changed |= add_origins(&mut origins, &result, [origin]);
                    }
                    continue;
                }
                if mentions_op(rhs, "createHandleForLib") {
                    if let Some((_, args)) = dx_op_call(code)
                        && let Some(handle) = args.get(1).and_then(|arg| operand_value(arg))
                    {
                        let incoming = origins_of(&origins, &handle);
                        changed |= add_origins(&mut origins, &result, incoming);
                    }
                    continue;
                }
                if mentions_op(rhs, "annotateHandle") {
                    if let Some((_, args)) = dx_op_call(code) {
                        for arg in &args {
                            if let Some(handle) = handle_value(arg) {
                                let incoming = origins_of(&origins, handle);
                                changed |= add_origins(&mut origins, &result, incoming);
                            }
                        }
                    }
                    continue;
                }
                if rhs.starts_with("phi ") && rhs.contains("%dx.types.Handle") {
                    let incoming: Vec<Origin> = phi_handle_values(rhs)
                        .into_iter()
                        .flat_map(|value| origins_of(&origins, &value))
                        .collect();
                    changed |= add_origins(&mut origins, &result, incoming);
                    continue;
                }
                if rhs.starts_with("select ") && rhs.contains("%dx.types.Handle") {
                    let incoming: Vec<Origin> = handle_values_in(rhs)
                        .into_iter()
                        .flat_map(|value| origins_of(&origins, &value))
                        .collect();
                    changed |= add_origins(&mut origins, &result, incoming);
                    continue;
                }
                if (rhs.starts_with("bitcast ") || rhs.starts_with("addrspacecast "))
                    && rhs.contains("%dx.types.Handle")
                {
                    let incoming: Vec<Origin> = handle_values_in(rhs)
                        .into_iter()
                        .flat_map(|value| origins_of(&origins, &value))
                        .collect();
                    changed |= add_origins(&mut origins, &result, incoming);
                    continue;
                }
                if rhs.starts_with("load ") && rhs.contains("%dx.types.Handle") {
                    let pointer = rhs
                        .split(", %dx.types.Handle* ")
                        .nth(1)
                        .and_then(|value| value.split_whitespace().next())
                        .map(str::to_owned);
                    if let Some(pointer) = pointer {
                        let incoming = pointers.get(&pointer).cloned().unwrap_or_default();
                        if incoming.is_empty() {
                            unresolved = true;
                        } else {
                            changed |= add_origins(&mut origins, &result, incoming);
                        }
                    } else {
                        unresolved = true;
                    }
                    continue;
                }
                if rhs.starts_with("load ")
                    && let Some(range) = global_range(rhs, globals)
                {
                    changed |= add_origins(
                        &mut origins,
                        &result,
                        [Origin::Binding {
                            class: range.class,
                            space: range.space,
                            base: range.lower,
                            index: IndexExpr::Literal(range.lower),
                        }],
                    );
                    continue;
                }
            }
            if code.starts_with("store ") && code.contains("%dx.types.Handle ") {
                let source = code
                    .strip_prefix("store ")
                    .and_then(|value| value.split(',').next())
                    .and_then(handle_value)
                    .map(str::to_owned);
                let destination = code
                    .split(", %dx.types.Handle* ")
                    .nth(1)
                    .and_then(|value| value.split_whitespace().next())
                    .map(str::to_owned);
                if let (Some(source), Some(destination)) = (source, destination) {
                    let incoming = origins_of(&origins, &source);
                    if !incoming.is_empty() {
                        let entry = pointers.entry(destination).or_default();
                        let before = entry.len();
                        entry.extend(incoming);
                        changed |= entry.len() != before;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    (origins, unresolved)
}

struct SiteWriter {
    lines: Vec<String>,
    site: usize,
    capacity: u32,
    stage: u32,
    unresolved: bool,
}

impl SiteWriter {
    fn emit(
        &mut self,
        access: BindingAccess,
        class: BindingClass,
        space: u32,
        base: u32,
        element: IndexExpr,
        heap: bool,
    ) {
        let site = self.site;
        self.site += 1;
        let prefix = format!("{PREFIX}.{site}");
        let mut lines = Vec::new();
        let element_value = match element {
            IndexExpr::Literal(value) => {
                if value == u32::MAX {
                    self.unresolved = true;
                }
                let element = if heap {
                    value
                } else {
                    value.wrapping_sub(base)
                };
                format!("{}", element as i32)
            }
            IndexExpr::Value(id) => {
                if heap || base == 0 {
                    id
                } else {
                    let name = format!("{prefix}.element");
                    lines.push(format!("  {name} = sub i32 {id}, {}", base as i32));
                    name
                }
            }
            IndexExpr::Unsupported => {
                self.unresolved = true;
                "-1".to_owned()
            }
        };
        let slot = format!("{prefix}.slot");
        lines.push(format!(
            "  {slot} = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 0, i32 undef, i32 undef, i32 1)"
        ));
        let cmp = format!("{prefix}.cmp");
        lines.push(format!("  {cmp} = icmp ult i32 {slot}, {}", self.capacity));
        let index = format!("{prefix}.index");
        lines.push(format!(
            "  {index} = select i1 {cmp}, i32 {slot}, i32 {}",
            self.capacity
        ));
        let record = format!("{prefix}.record");
        lines.push(format!("  {record} = shl i32 {index}, 5"));
        let address = format!("{prefix}.address");
        lines.push(format!("  {address} = add i32 {record}, {HEADER_BYTES}"));
        let flags = access_flags(access);
        let class = class_code(class);
        let words: [String; 8] = if heap {
            [
                format!("{}", KIND_HEAP as i32),
                format!("{}", flags as i32),
                format!("{}", self.stage as i32),
                "0".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
                element_value,
                "0".to_owned(),
            ]
        } else {
            [
                format!("{}", KIND_BINDING as i32),
                format!("{}", flags as i32),
                format!("{}", self.stage as i32),
                format!("{}", class as i32),
                format!("{}", space as i32),
                format!("{}", base as i32),
                element_value,
                "0".to_owned(),
            ]
        };
        for (index, word) in words.iter().enumerate() {
            let offset = index * 4;
            let target = if offset == 0 {
                address.clone()
            } else {
                let name = format!("{prefix}.o{index}");
                lines.push(format!("  {name} = add i32 {address}, {offset}"));
                name
            };
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 {target}, i32 undef, i32 {word}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        }
        self.lines.push(lines.join("\n"));
    }
}

fn collect_sites(
    body: &[String],
    origins: &HashMap<String, BTreeSet<Origin>>,
    unresolved: &mut bool,
    capacity: u32,
    stage: TraceStage,
) -> (Vec<(usize, Vec<String>)>, usize) {
    let mut writer = SiteWriter {
        lines: Vec::new(),
        site: 0,
        capacity,
        stage: stage_code(stage.shader_stage()),
        unresolved: *unresolved,
    };
    let mut insertions = Vec::new();
    for (index, line) in body.iter().enumerate() {
        let code = strip_comment(line).trim();
        if code.is_empty() || code.starts_with("declare ") {
            continue;
        }
        if let Some((base, args)) = dx_op_call(code) {
            if matches!(
                base.as_str(),
                "createHandle"
                    | "createHandleFromBinding"
                    | "createHandleFromHeap"
                    | "annotateHandle"
                    | "createHandleForLib"
            ) {
                continue;
            }
            let (read, write) = intrinsic_access(&base);
            let access = BindingAccess::from_bools(read, write);
            let before = writer.site;
            let mut seen = BTreeSet::new();
            for arg in &args {
                let Some(handle) = handle_value(arg) else {
                    continue;
                };
                let Some(entries) = origins.get(handle) else {
                    writer.unresolved = true;
                    continue;
                };
                for origin in entries {
                    if !seen.insert(origin.clone()) {
                        continue;
                    }
                    match origin {
                        Origin::Binding {
                            class,
                            space,
                            base,
                            index,
                        } => writer.emit(access, *class, *space, *base, index.clone(), false),
                        Origin::Heap { index } => writer.emit(
                            access,
                            BindingClass::ShaderResource,
                            0,
                            0,
                            index.clone(),
                            true,
                        ),
                    }
                }
            }
            if writer.site > before {
                let lines: Vec<String> = std::mem::take(&mut writer.lines);
                insertions.push((index, lines));
            }
            continue;
        }
        if handle_type_occurs(code)
            && !code.starts_with("phi ")
            && !code.starts_with("bitcast ")
            && !code.starts_with("addrspacecast ")
            && !code.starts_with("select ")
            && !code.starts_with("load ")
            && !code.starts_with("store ")
            && !code.starts_with("alloca ")
            && !code.starts_with("ret ")
        {
            writer.unresolved = true;
        }
    }
    *unresolved = writer.unresolved;
    (insertions, writer.site)
}

fn is_alloca_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with('%')
        && trimmed
            .split_once(" = ")
            .is_some_and(|(_, rest)| rest.starts_with("alloca "))
}

fn instrument_entry(
    mut module: ModuleText,
    entry: EntryPoint,
    stage: TraceStage,
    capacity: u32,
    reserved_uav_slots: u32,
    ir: &str,
) -> Result<Instrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::AccessTraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    if let Some(actual) = module.entry_stage(&entry)?
        && actual != stage
    {
        return Err(Error::DxilUnsupported(format!(
            "shader is a {} shader, not {}",
            actual.name(),
            stage.name()
        )));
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
    let resources = parse_resources(ir);
    let globals = parse_resource_globals(ir);
    let (origins, mut unresolved) = compute_origins(&original, &resources, &globals);
    let (insertions, sites) = collect_sites(&original, &origins, &mut unresolved, capacity, stage);
    if sites == 0 {
        return Ok(Instrumented {
            ir: ir.to_owned(),
            uav_slot: 0,
            buffer_bytes: 0,
            sites: 0,
            unresolved,
        });
    }
    let library = module.is_library();
    let resource = module.add_trace_uav(entry.node, reserved_uav_slots, library)?;
    module.ensure_stage_flags(entry.node, stage)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    module.ensure_declaration(
        "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
        "nounwind",
    );
    module.ensure_declaration(
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle_lines = module.handle_access(&resource, binding, library)?;
    let insertion_map: HashMap<usize, Vec<String>> = insertions.into_iter().collect();
    let mut hoisted_allocas = Vec::new();
    let mut body = Vec::new();
    for (index, line) in original.into_iter().enumerate() {
        if is_alloca_line(&line) {
            hoisted_allocas.push(line);
        } else {
            body.push(line);
        }
        if let Some(lines) = insertion_map.get(&index) {
            body.extend(lines.iter().cloned());
        }
    }
    let mut rewritten = hoisted_allocas;
    rewritten.extend(handle_lines);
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
    let buffer_bytes =
        u64::from(HEADER_BYTES) + u64::from(capacity.saturating_add(1)) * u64::from(RECORD_BYTES);
    let ir = module.finish();
    Ok(Instrumented {
        ir,
        uav_slot: resource.slot,
        buffer_bytes,
        sites,
        unresolved,
    })
}

pub fn instrument(
    ir: &str,
    stage: TraceStage,
    capacity: u32,
    reserved_uav_slots: u32,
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
    instrument_entry(module, entry, stage, capacity, reserved_uav_slots, ir)
}

pub fn instrument_library(
    ir: &str,
    export: &str,
    stage: TraceStage,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module.library_entry(export, stage)?;
    instrument_entry(module, entry, stage, capacity, reserved_uav_slots, ir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn res_bind_accepts_zero_initializer() {
        assert_eq!(
            parse_res_bind("%dx.types.ResBind zeroinitializer"),
            Some((0, 0, 0, 0))
        );
        assert_eq!(
            parse_res_bind("%dx.types.ResBind { i32 1, i32 2, i32 3, i8 1 }"),
            Some((1, 2, 3, 1))
        );
    }
}
