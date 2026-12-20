use std::collections::{BTreeSet, HashMap};

use crate::binding::BindingKind;
use crate::heap::HeapKind;

use super::access::{
    call_parts, constant_arg, definition, handle_variables, mentions_op, strip_comment,
};

const RESOURCE_KIND_MASK: u32 = 0xff;
const RESOURCE_KIND_UAV: u32 = 0x1000;
const RESOURCE_KIND_SAMPLER_COMPARISON: u32 = 0x8000;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeapBindingInfo {
    pub heap: HeapKind,
    pub index: Option<u32>,
    pub kind: BindingKind,
    pub name: String,
    pub size: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Entry {
    origin: Option<(HeapKind, Option<u32>)>,
    kind: Option<BindingKind>,
    size: Option<u32>,
}

fn binding_kind(code: u32, heap: HeapKind) -> Option<BindingKind> {
    let base = code & RESOURCE_KIND_MASK;
    let uav = code & RESOURCE_KIND_UAV != 0;
    if heap == HeapKind::Sampler {
        return Some(BindingKind::Sampler {
            comparison: code & RESOURCE_KIND_SAMPLER_COMPARISON != 0,
        });
    }
    Some(match base {
        1..=9 => {
            if uav {
                BindingKind::StorageImage { read_only: false }
            } else {
                BindingKind::SampledImage {
                    depth: false,
                    arrayed: matches!(base, 6..=9),
                    multisampled: matches!(base, 3 | 8),
                    combined: false,
                }
            }
        }
        10..=12 => BindingKind::StorageBuffer { read_only: !uav },
        13 => BindingKind::UniformBuffer,
        15 => BindingKind::StorageBuffer { read_only: true },
        14 => BindingKind::Sampler {
            comparison: code & RESOURCE_KIND_SAMPLER_COMPARISON != 0,
        },
        16 => BindingKind::AccelerationStructure,
        _ => return None,
    })
}

fn resource_properties(arg: &str) -> Option<(u32, Option<u32>)> {
    let open = arg.find('{')?;
    let close = arg.rfind('}')?;
    let fields: Vec<u32> = arg[open + 1..close]
        .split(',')
        .filter_map(|field| field.split_whitespace().last()?.parse::<u32>().ok())
        .collect();
    let code = *fields.first()?;
    let second = fields.get(1).copied();
    Some((code, second))
}

fn copy_fields(target: &mut Entry, source: Entry) -> bool {
    let mut changed = false;
    if target.origin.is_none() && source.origin.is_some() {
        target.origin = source.origin;
        changed = true;
    }
    if target.kind.is_none() && source.kind.is_some() {
        target.kind = source.kind;
        target.size = source.size;
        changed = true;
    }
    changed
}

fn handle_origin(line: &str) -> Option<Entry> {
    let (_, args) = call_parts(line)?;
    let index = args.get(1).and_then(|arg| constant_arg(arg));
    let sampler = args
        .get(2)
        .and_then(|arg| arg.split_whitespace().last())
        .is_some_and(|value| value == "true");
    Some(Entry {
        origin: Some((
            if sampler {
                HeapKind::Sampler
            } else {
                HeapKind::Resource
            },
            index,
        )),
        kind: None,
        size: None,
    })
}

fn phi_values(rhs: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = rhs;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            break;
        };
        let value = after[..close].split(',').next().unwrap_or("").trim();
        if value.starts_with('%') {
            values.push(value.to_owned());
        }
        rest = &after[close + 1..];
    }
    values
}

pub fn bindings(ir: &str) -> Vec<HeapBindingInfo> {
    if ir.trim().is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = ir
        .lines()
        .map(strip_comment)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut entries: HashMap<String, Entry> = HashMap::new();
    let mut pointers: HashMap<String, Entry> = HashMap::new();
    for _ in 0..16 {
        let mut changed = false;
        for line in &lines {
            if let Some(result) = definition(line) {
                if mentions_op(line, "createHandleFromHeap") {
                    if let Some(entry) = handle_origin(line) {
                        let target = entries.entry(result).or_default();
                        if target.origin != entry.origin {
                            target.origin = entry.origin;
                            changed = true;
                        }
                    }
                    continue;
                }
                let update = if mentions_op(line, "annotateHandle") {
                    call_parts(line).and_then(|(_, args)| {
                        let handle = handle_variables(args.get(1)?).first()?.clone();
                        let (code, second) = resource_properties(args.get(2)?)?;
                        let mut next = entries.get(&handle).copied().unwrap_or_default();
                        let heap = next.origin.map_or(HeapKind::Resource, |origin| origin.0);
                        if let Some(kind) = binding_kind(code, heap) {
                            next.kind = Some(kind);
                            next.size = matches!(code & RESOURCE_KIND_MASK, 11..=13)
                                .then(|| second.filter(|size| *size > 0))
                                .flatten();
                        }
                        Some(next)
                    })
                } else if mentions_op(line, "createHandleForLib") {
                    call_parts(line).and_then(|(_, args)| {
                        let handle = args.get(1)?.split_whitespace().last()?;
                        entries.get(handle).copied()
                    })
                } else if line.contains(" = phi ") && line.contains("%dx.types.Handle") {
                    if let Some((_, rhs)) = line.split_once(" = ") {
                        let mut merged = Entry::default();
                        for value in phi_values(rhs) {
                            if let Some(entry) = entries.get(&value) {
                                merged.origin = merged.origin.or(entry.origin);
                                if merged.kind.is_none() {
                                    merged.kind = entry.kind;
                                    merged.size = entry.size;
                                }
                            }
                        }
                        Some(merged)
                    } else {
                        None
                    }
                } else if (line.contains(" = select ") || line.contains(" = bitcast "))
                    && line.contains("%dx.types.Handle")
                {
                    let mut merged = Entry::default();
                    for handle in handle_variables(line) {
                        if let Some(entry) = entries.get(&handle) {
                            merged.origin = merged.origin.or(entry.origin);
                            if merged.kind.is_none() {
                                merged.kind = entry.kind;
                                merged.size = entry.size;
                            }
                        }
                    }
                    Some(merged)
                } else if line.contains(" = load ") && line.contains("%dx.types.Handle") {
                    let pointer = line
                        .split(", %dx.types.Handle* ")
                        .nth(1)
                        .and_then(|value| value.split_whitespace().next())
                        .map(str::to_owned);
                    pointer.and_then(|pointer| pointers.get(&pointer).copied())
                } else {
                    None
                };
                if let Some(update) = update {
                    let target = entries.entry(result).or_default();
                    if copy_fields(target, update) {
                        changed = true;
                    }
                }
            }
            if line.starts_with("store ") && line.contains("%dx.types.Handle") {
                let source = handle_variables(line).first().cloned();
                let destination = line
                    .split(", %dx.types.Handle* ")
                    .nth(1)
                    .and_then(|value| value.split_whitespace().next())
                    .map(str::to_owned);
                if let (Some(source), Some(destination)) = (source, destination)
                    && let Some(entry) = entries.get(&source).copied()
                {
                    let target = pointers.entry(destination).or_default();
                    if copy_fields(target, entry) {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut bindings = BTreeSet::new();
    for entry in entries.into_values() {
        let (Some((heap, index)), Some(kind)) = (entry.origin, entry.kind) else {
            continue;
        };
        bindings.insert(HeapBindingInfo {
            heap,
            index,
            kind,
            name: "-".to_owned(),
            size: entry.size,
        });
    }
    bindings.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATIC_IR: &str = r#"
  %1 = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 2, i1 false, i1 false)  ; CreateHandleFromHeap(index,samplerHeap,nonUniformIndex)
  %2 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %1, %dx.types.ResourceProperties { i32 2, i32 1033 })  ; AnnotateHandle(res,props)
  %3 = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 %idx, i1 true, i1 false)  ; CreateHandleFromHeap(index,samplerHeap,nonUniformIndex)
  %4 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %3, %dx.types.ResourceProperties { i32 14, i32 0 })  ; AnnotateHandle(res,props)
  %5 = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 7, i1 false, i1 false)  ; CreateHandleFromHeap(index,samplerHeap,nonUniformIndex)
  %6 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %5, %dx.types.ResourceProperties { i32 4108, i32 16 })  ; AnnotateHandle(res,props)
"#;

    #[test]
    fn parses_resource_and_sampler_heap_bindings_with_static_and_dynamic_indices() {
        let bindings = bindings(STATIC_IR);
        assert_eq!(bindings.len(), 3, "{bindings:?}");
        assert_eq!(bindings[0].heap, HeapKind::Resource);
        assert_eq!(bindings[0].index, Some(2));
        assert_eq!(bindings[0].size, None);
        assert!(matches!(bindings[0].kind, BindingKind::SampledImage { .. }));
        assert_eq!(bindings[1].heap, HeapKind::Resource);
        assert_eq!(bindings[1].index, Some(7));
        assert_eq!(bindings[1].size, Some(16));
        assert_eq!(
            bindings[1].kind,
            BindingKind::StorageBuffer { read_only: false }
        );
        assert_eq!(bindings[2].heap, HeapKind::Sampler);
        assert_eq!(bindings[2].index, None);
        assert_eq!(bindings[2].kind, BindingKind::Sampler { comparison: false });
    }
}
