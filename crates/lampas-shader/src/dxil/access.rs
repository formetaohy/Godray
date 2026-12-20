use std::collections::{BTreeSet, HashMap};

use crate::access::{AccessSet, Binding, BindingClass, BindingSpan, HeapIndex};
use crate::heap::HeapKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    pub(crate) class: BindingClass,
    pub(crate) space: u32,
    pub(crate) lower: u32,
    pub(crate) upper: u32,
}

pub(crate) fn class_of(code: u8) -> BindingClass {
    match code {
        1 => BindingClass::UnorderedAccess,
        2 => BindingClass::ConstantBuffer,
        _ => BindingClass::ShaderResource,
    }
}

pub(crate) fn is_write_intrinsic(name: &str) -> bool {
    super::linalg::is_write_intrinsic(name)
        || matches!(
            name,
            "bufferStore"
                | "rawBufferStore"
                | "typedBufferStore"
                | "textureStore"
                | "bufferUpdateCounter"
                | "atomicBinOp"
                | "atomicCompareExchange"
                | "atomicCompareExchangeWeak"
                | "tiledStore"
        )
}

pub(crate) fn intrinsic_access(name: &str) -> (bool, bool) {
    if matches!(
        name,
        "atomicBinOp"
            | "atomicCompareExchange"
            | "atomicCompareExchangeWeak"
            | "linAlgMatrixAccumulateToDescriptor"
            | "linAlgMatrixAccumulateToMemory"
            | "linAlgVectorAccumulateToDescriptor"
    ) {
        return (true, true);
    }
    let write = is_write_intrinsic(name);
    (!write, write)
}

fn split_top_level(text: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    for ch in text.chars() {
        if quoted {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            continue;
        }
        match ch {
            '"' => {
                quoted = true;
                current.push(ch);
            }
            '(' | '[' | '{' | '<' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' | '>' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                fields.push(current.trim().to_owned());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        fields.push(current.trim().to_owned());
    }
    fields
}

pub(crate) fn trailing_int(text: &str) -> Option<i64> {
    let token = text.split_whitespace().last()?;
    token.parse::<i64>().ok()
}

pub(crate) fn constant_arg(text: &str) -> Option<u32> {
    let rest = text.trim();
    if rest.contains('%') {
        return None;
    }
    let value = rest.split_whitespace().last()?.parse::<u32>().ok()?;
    Some(value)
}

fn metadata_nodes(ir: &str) -> HashMap<u32, String> {
    let mut nodes = HashMap::new();
    for line in ir.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('!') else {
            continue;
        };
        let Some((id_text, value)) = rest.split_once(" = ") else {
            continue;
        };
        let Ok(id) = id_text.trim().parse::<u32>() else {
            continue;
        };
        let value = value.trim();
        if let Some(inner) = value
            .strip_prefix("!{")
            .and_then(|text| text.strip_suffix('}'))
        {
            nodes.insert(id, inner.to_owned());
        }
    }
    nodes
}

fn node_ref(text: &str) -> Option<u32> {
    let value = text.trim().strip_prefix('!')?;
    value.parse().ok()
}

fn parse_resource_id(field: &str) -> Option<u32> {
    let value = trailing_int(field)?;
    u32::try_from(value).ok()
}

#[derive(Clone)]
pub(crate) struct ResourceEntry {
    id: u32,
    class_code: u8,
    class: BindingClass,
    space: u32,
    lower: u32,
    upper: u32,
    symbol: Option<String>,
}

fn resource_symbol(field: &str) -> Option<String> {
    let at = field.find('@')?;
    Some(field[at..].trim().to_owned())
}

pub(crate) fn parse_resource_entries(ir: &str) -> Vec<ResourceEntry> {
    let nodes = metadata_nodes(ir);
    let mut result = Vec::new();
    let resources = ir.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("!dx.resources = ")?.trim();
        let inner = rest.strip_prefix("!{")?.strip_suffix('}')?.trim();
        node_ref(inner)
    });
    let Some(resources) = resources else {
        return result;
    };
    let Some(root) = nodes.get(&resources) else {
        return result;
    };
    let lists = split_top_level(root);
    for (class_code, list_field) in lists.iter().enumerate().take(4) {
        let Some(list_id) = node_ref(list_field) else {
            continue;
        };
        let Some(list) = nodes.get(&list_id) else {
            continue;
        };
        for record_field in split_top_level(list) {
            let Some(record_id) = node_ref(&record_field) else {
                continue;
            };
            let Some(record) = nodes.get(&record_id) else {
                continue;
            };
            let fields = split_top_level(record);
            if fields.len() < 6 {
                continue;
            }
            let Some(id) = parse_resource_id(&fields[0]) else {
                continue;
            };
            let space = parse_resource_id(&fields[3]).unwrap_or(0);
            let lower = parse_resource_id(&fields[4]).unwrap_or(0);
            let count = parse_resource_id(&fields[5]).unwrap_or(1).max(1);
            let upper = lower.saturating_add(count).saturating_sub(1);
            result.push(ResourceEntry {
                id,
                class_code: u8::try_from(class_code).unwrap_or(0),
                class: class_of(u8::try_from(class_code).unwrap_or(0)),
                space,
                lower,
                upper,
                symbol: fields.get(1).and_then(|field| resource_symbol(field)),
            });
        }
    }
    result
}

pub(crate) fn parse_resources(ir: &str) -> HashMap<(u8, u32), Range> {
    let mut result = HashMap::new();
    for entry in parse_resource_entries(ir) {
        result.insert(
            (entry.class_code, entry.id),
            Range {
                class: entry.class,
                space: entry.space,
                lower: entry.lower,
                upper: entry.upper,
            },
        );
    }
    result
}

pub(crate) fn parse_resource_globals(ir: &str) -> HashMap<String, Range> {
    let mut result = HashMap::new();
    for entry in parse_resource_entries(ir) {
        let Some(symbol) = entry.symbol else {
            continue;
        };
        result.insert(
            symbol,
            Range {
                class: entry.class,
                space: entry.space,
                lower: entry.lower,
                upper: entry.upper,
            },
        );
    }
    result
}

pub(crate) fn global_range(line: &str, globals: &HashMap<String, Range>) -> Option<Range> {
    globals
        .iter()
        .find(|(symbol, _)| line.contains(symbol.as_str()))
        .map(|(_, range)| *range)
}

pub(crate) fn operand_value(arg: &str) -> Option<String> {
    let token = arg.split_whitespace().last()?;
    token
        .starts_with('%')
        .then(|| token.trim_end_matches([')', ',']).to_owned())
}

pub(crate) fn strip_comment(line: &str) -> &str {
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

pub(crate) fn handle_variables(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let needle = "%dx.types.Handle %";
    let mut offset = 0usize;
    while let Some(found) = text[offset..].find(needle) {
        let start = offset + found + needle.len();
        let rest = &text[start..];
        let end = rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '$'))
            .unwrap_or(rest.len());
        if end > 0 {
            let name = format!("%{}", &rest[..end]);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        offset = start + end;
    }
    names
}

fn handle_pointers(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let needle = "%dx.types.Handle* %";
    let mut offset = 0usize;
    while let Some(found) = text[offset..].find(needle) {
        let start = offset + found + needle.len();
        let rest = &text[start..];
        let end = rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '$'))
            .unwrap_or(rest.len());
        if end > 0 {
            names.push(format!("%{}", &rest[..end]));
        }
        offset = start + end;
    }
    names
}

pub(crate) fn mentions_op(text: &str, name: &str) -> bool {
    let needle = format!("dx.op.{name}");
    let mut offset = 0;
    while let Some(found) = text[offset..].find(&needle) {
        let end = offset + found + needle.len();
        if text[end..]
            .chars()
            .next()
            .is_none_or(|ch| matches!(ch, '(' | '"' | '.'))
        {
            return true;
        }
        offset = end;
    }
    false
}

pub(crate) fn call_parts(line: &str) -> Option<(&str, Vec<String>)> {
    let callee_start = line.find("dx.op.")?;
    let after = &line[callee_start + "dx.op.".len()..];
    let open = after.find('(')?;
    let full_name = after[..open].trim_end_matches('"');
    let base = full_name
        .split('.')
        .next()
        .unwrap_or(full_name)
        .trim_matches('"');
    let rest = &after[open + 1..];
    let close = rest.find(")  ; ").or_else(|| rest.rfind(')'))?;
    let args = split_top_level(&rest[..close]);
    Some((base, args))
}

fn parse_res_bind(text: &str) -> Option<Range> {
    if text.trim().ends_with("zeroinitializer") {
        return Some(Range {
            class: class_of(0),
            space: 0,
            lower: 0,
            upper: 0,
        });
    }
    let open = text.find('{')?;
    let close = text.rfind('}')?;
    let fields = split_top_level(&text[open + 1..close]);
    if fields.len() < 4 {
        return None;
    }
    let lower = parse_resource_id(&fields[0])?;
    let upper = parse_resource_id(&fields[1])?;
    let space = parse_resource_id(&fields[2])?;
    let class_code = trailing_int(&fields[3])?;
    if !(0..=255).contains(&class_code) {
        return None;
    }
    Some(Range {
        class: class_of(class_code as u8),
        space,
        lower,
        upper: upper.max(lower),
    })
}

pub(crate) fn definition(line: &str) -> Option<String> {
    let line = line.trim_start();
    let rest = line.strip_prefix('%')?;
    let end = rest.find(char::is_whitespace)?;
    Some(format!("%{}", &rest[..end]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Binding(Range),
    Heap { heap: HeapKind, index: Option<u32> },
}

fn parse_heap_origin(line: &str) -> Option<Origin> {
    let (_, args) = call_parts(line)?;
    let index = args.get(1).and_then(|arg| constant_arg(arg));
    let sampler = args
        .get(2)
        .and_then(|arg| arg.split_whitespace().last())
        .is_some_and(|value| value == "true");
    Some(Origin::Heap {
        heap: if sampler {
            HeapKind::Sampler
        } else {
            HeapKind::Resource
        },
        index,
    })
}

fn parse_origin(line: &str) -> Option<Origin> {
    if !mentions_op(line, "createHandleFromBinding") {
        return None;
    }
    let (_, args) = call_parts(line)?;
    let mut range = parse_res_bind(args.get(1)?)?;
    if let Some(index) = args.get(2).and_then(|arg| constant_arg(arg)) {
        range.lower = index;
        range.upper = index;
    }
    Some(Origin::Binding(range))
}

fn parse_create_handle(line: &str, resources: &HashMap<(u8, u32), Range>) -> Option<Origin> {
    if !mentions_op(line, "createHandle") {
        return None;
    }
    let (_, args) = call_parts(line)?;
    let class_code = trailing_int(args.get(1)?)?;
    if !(0..=255).contains(&class_code) {
        return None;
    }
    let class_code = class_code as u8;
    let range_id = u32::try_from(trailing_int(args.get(2)?)?).ok()?;
    let mut range = *resources.get(&(class_code, range_id))?;
    if let Some(index) = args.get(3).and_then(|arg| constant_arg(arg)) {
        range.lower = index;
        range.upper = index;
    }
    Some(Origin::Binding(range))
}

pub(crate) fn access(ir: &str) -> Option<AccessSet> {
    if ir.trim().is_empty() {
        return None;
    }
    let resources = parse_resources(ir);
    let globals = parse_resource_globals(ir);
    let lines: Vec<&str> = ir
        .lines()
        .map(strip_comment)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut origins: HashMap<String, Origin> = HashMap::new();
    let mut pointer_origins: HashMap<String, Origin> = HashMap::new();
    for _ in 0..8 {
        let mut changed = false;
        for line in &lines {
            let Some(result) = definition(line) else {
                continue;
            };
            let origin = if mentions_op(line, "createHandleFromHeap") {
                parse_heap_origin(line)
            } else if mentions_op(line, "createHandleFromBinding") {
                parse_origin(line)
            } else if mentions_op(line, "createHandle") {
                parse_create_handle(line, &resources)
            } else if mentions_op(line, "createHandleForLib") {
                call_parts(line).and_then(|(_, args)| {
                    let handle = operand_value(args.get(1)?)?;
                    origins.get(&handle).copied()
                })
            } else if mentions_op(line, "annotateHandle") {
                call_parts(line).and_then(|(_, args)| {
                    let handle = handle_variables(args.get(1)?).first()?.clone();
                    origins.get(&handle).copied()
                })
            } else if line.contains(" = load ") && line.contains("%dx.types.Handle") {
                handle_pointers(line)
                    .first()
                    .and_then(|pointer| pointer_origins.get(pointer).copied())
            } else if line.contains(" = load ") {
                global_range(line, &globals).map(Origin::Binding)
            } else {
                None
            };
            if let Some(origin) = origin
                && origins.get(&result) != Some(&origin)
            {
                origins.insert(result, origin);
                changed = true;
            }
        }
        for line in &lines {
            if !line.starts_with("store ") || !line.contains("%dx.types.Handle") {
                continue;
            }
            let Some(pointer) = handle_pointers(line).into_iter().next() else {
                continue;
            };
            let handles = handle_variables(line);
            let Some(source) = handles.first() else {
                continue;
            };
            let Some(origin) = origins.get(source).copied() else {
                continue;
            };
            if pointer_origins.get(&pointer) != Some(&origin) {
                pointer_origins.insert(pointer, origin);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut read_ranges = BTreeSet::new();
    let mut write_ranges = BTreeSet::new();
    let mut heap_reads = BTreeSet::new();
    let mut heap_writes = BTreeSet::new();
    let mut complete = true;
    for line in &lines {
        if !line.contains("call ") || !line.contains("dx.op.") {
            continue;
        }
        let Some((name, _)) = call_parts(line) else {
            continue;
        };
        if matches!(
            name,
            "createHandle" | "createHandleFromBinding" | "annotateHandle" | "createHandleForLib"
        ) {
            continue;
        }
        let handles = handle_variables(line);
        if handles.is_empty() {
            continue;
        }
        let (read, write) = intrinsic_access(name);
        for handle in handles {
            let Some(origin) = origins.get(&handle).copied() else {
                complete = false;
                continue;
            };
            let Origin::Binding(range) = origin else {
                if let Origin::Heap { heap, index } = origin {
                    let entry = HeapIndex::new(heap, index);
                    if read {
                        heap_reads.insert(entry);
                    }
                    if write {
                        heap_writes.insert(entry);
                    }
                }
                continue;
            };
            let span = BindingSpan::new(range.class, range.space, range.lower, range.upper);
            if range.upper == u32::MAX || range.upper.saturating_sub(range.lower) > 4096 {
                if read {
                    read_ranges.insert(span);
                }
                if write {
                    write_ranges.insert(span);
                }
                continue;
            }
            for register in range.lower..=range.upper {
                let binding = Binding::new(range.class, range.space, register);
                if read {
                    reads.insert(binding);
                }
                if write {
                    writes.insert(binding);
                }
            }
        }
    }
    Some(AccessSet {
        reads,
        writes,
        read_ranges,
        write_ranges,
        heap_reads,
        heap_writes,
        complete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::BindingClass;

    #[test]
    fn access_tracks_static_and_dynamic_heap_descriptor_roles() {
        use crate::heap::HeapKind;

        let ir = r#"
define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 %idx, i1 false, i1 false)
  %2 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %1, %dx.types.ResourceProperties { i32 4108, i32 4 })
  call void @dx.op.rawBufferStore.i32(i32 140, %dx.types.Handle %2, i32 %i, i32 0, i32 %v, i32 undef, i32 undef, i32 undef, i8 1, i32 4)
  %3 = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 2, i1 false, i1 false)
  %4 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %3, %dx.types.ResourceProperties { i32 2, i32 1033 })
  %5 = call %dx.types.ResRet.f32 @dx.op.textureLoad.f32(i32 66, %dx.types.Handle %4, i32 0, i32 0, i32 0, i32 0, i32 undef, i32 undef)
  ret void
}
"#;
        let access = access(ir).expect("access set");
        assert!(access.complete);
        assert!(
            access
                .heap_writes
                .contains(&HeapIndex::new(HeapKind::Resource, None))
        );
        assert!(
            access
                .heap_reads
                .contains(&HeapIndex::new(HeapKind::Resource, Some(2)))
        );
        assert!(access.reads.is_empty() && access.writes.is_empty());
    }

    #[test]
    fn access_accepts_zero_initialized_resource_binding() {
        let ir = r#"
define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandleFromBinding(i32 217, %dx.types.ResBind zeroinitializer, i32 0, i1 false)
  %2 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %1, %dx.types.ResourceProperties { i32 10, i32 265 })
  %3 = call %dx.types.ResRet.f32 @dx.op.bufferLoad.f32(i32 68, %dx.types.Handle %2, i32 0, i32 undefined)
  ret void
}
"#;
        let access = access(ir).expect("access set");
        assert!(access.complete);
        assert!(
            access
                .reads
                .contains(&Binding::new(BindingClass::ShaderResource, 0, 0))
        );
        assert!(access.writes.is_empty());
    }
}
