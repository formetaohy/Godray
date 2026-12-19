use std::collections::{BTreeSet, HashMap};

use crate::access::{AccessSet, Binding, BindingClass, BindingSpan};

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
    matches!(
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

fn trailing_int(text: &str) -> Option<i64> {
    let token = text.split_whitespace().last()?;
    token.parse::<i64>().ok()
}

fn constant_arg(text: &str) -> Option<u32> {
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

pub(crate) fn parse_resources(ir: &str) -> HashMap<(u8, u32), Range> {
    let nodes = metadata_nodes(ir);
    let mut result = HashMap::new();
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
            result.insert(
                (u8::try_from(class_code).unwrap_or(0), id),
                Range {
                    class: class_of(u8::try_from(class_code).unwrap_or(0)),
                    space,
                    lower,
                    upper,
                },
            );
        }
    }
    result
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

fn handle_variables(text: &str) -> Vec<String> {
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

pub(crate) fn call_parts(line: &str) -> Option<(&str, Vec<String>)> {
    let callee_start = line.find("@dx.op.")?;
    let after = &line[callee_start + "@dx.op.".len()..];
    let open = after.find('(')?;
    let full_name = &after[..open];
    let base = full_name.split('.').next().unwrap_or(full_name);
    let rest = &after[open + 1..];
    let close = rest.find(")  ; ").or_else(|| rest.rfind(')'))?;
    let args = split_top_level(&rest[..close]);
    Some((base, args))
}

fn parse_res_bind(text: &str) -> Option<Range> {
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

fn definition(line: &str) -> Option<String> {
    let line = line.trim_start();
    let rest = line.strip_prefix('%')?;
    let end = rest.find(char::is_whitespace)?;
    Some(format!("%{}", &rest[..end]))
}

fn parse_origin(line: &str) -> Option<Range> {
    if !line.contains("@dx.op.createHandleFromBinding(") {
        return None;
    }
    let (_, args) = call_parts(line)?;
    let mut range = parse_res_bind(args.get(1)?)?;
    if let Some(index) = args.get(2).and_then(|arg| constant_arg(arg)) {
        range.lower = index;
        range.upper = index;
    }
    Some(range)
}

fn parse_create_handle(line: &str, resources: &HashMap<(u8, u32), Range>) -> Option<Range> {
    if !line.contains("@dx.op.createHandle(") {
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
    Some(range)
}

pub(crate) fn access(ir: &str) -> Option<AccessSet> {
    if ir.trim().is_empty() {
        return None;
    }
    let resources = parse_resources(ir);
    let lines: Vec<&str> = ir
        .lines()
        .map(strip_comment)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut origins: HashMap<String, Range> = HashMap::new();
    let mut pointer_origins: HashMap<String, Range> = HashMap::new();
    let mut opaque: std::collections::HashSet<String> = std::collections::HashSet::new();
    for _ in 0..8 {
        let mut changed = false;
        for line in &lines {
            let Some(result) = definition(line) else {
                continue;
            };
            if line.contains("@dx.op.createHandleFromHeap(") {
                if opaque.insert(result) {
                    changed = true;
                }
                continue;
            }
            let range = if line.contains("@dx.op.createHandleFromBinding(") {
                parse_origin(line)
            } else if line.contains("@dx.op.createHandle(") {
                parse_create_handle(line, &resources)
            } else if line.contains("@dx.op.annotateHandle(") {
                call_parts(line).and_then(|(_, args)| {
                    let handle = handle_variables(args.get(1)?).first()?.clone();
                    if opaque.contains(&handle) {
                        opaque.insert(result.clone());
                        return None;
                    }
                    origins.get(&handle).copied()
                })
            } else if line.contains(" = load ") && line.contains("%dx.types.Handle") {
                handle_pointers(line)
                    .first()
                    .and_then(|pointer| pointer_origins.get(pointer).copied())
            } else {
                None
            };
            if let Some(range) = range
                && origins.get(&result) != Some(&range)
            {
                origins.insert(result, range);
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
            let Some(range) = origins.get(source).copied() else {
                continue;
            };
            if pointer_origins.get(&pointer) != Some(&range) {
                pointer_origins.insert(pointer, range);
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
    let mut complete = true;
    for line in &lines {
        if !line.contains("call ") || !line.contains("@dx.op.") {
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
        let write = is_write_intrinsic(name);
        for handle in handles {
            if opaque.contains(&handle) {
                continue;
            }
            let Some(range) = origins.get(&handle).copied() else {
                if write {
                    complete = false;
                }
                continue;
            };
            let span = BindingSpan::new(range.class, range.space, range.lower, range.upper);
            if range.upper == u32::MAX || range.upper.saturating_sub(range.lower) > 4096 {
                if write {
                    write_ranges.insert(span);
                } else {
                    read_ranges.insert(span);
                }
                continue;
            }
            for register in range.lower..=range.upper {
                let binding = Binding::new(range.class, range.space, register);
                if write {
                    writes.insert(binding);
                } else {
                    reads.insert(binding);
                }
            }
        }
    }
    Some(AccessSet {
        reads,
        writes,
        read_ranges,
        write_ranges,
        complete,
    })
}
