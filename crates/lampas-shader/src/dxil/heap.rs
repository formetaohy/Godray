use std::collections::HashMap;

use crate::binding::BindingKind;
use crate::heap::HeapKind;
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutOrigin, LayoutType};

use super::access::{
    call_parts, constant_arg, definition, handle_variables, mentions_op, strip_comment,
};

const RESOURCE_KIND_MASK: u32 = 0xff;
const RESOURCE_KIND_UAV: u32 = 0x1000;
const RESOURCE_KIND_SAMPLER_COMPARISON: u32 = 0x8000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeapBindingInfo {
    pub heap: HeapKind,
    pub index: Option<u32>,
    pub kind: BindingKind,
    pub name: String,
    pub size: Option<u32>,
    pub layout: Option<LayoutType>,
}

fn raw_layout(name: &str, size: u32) -> Option<LayoutType> {
    if size == 0 {
        return None;
    }
    let scalar = ScalarType {
        kind: ScalarKind::UnsignedInt,
        width: 32,
    };
    let mut members = Vec::new();
    let mut offset = 0u32;
    let mut index = 0u32;
    if size <= 16 && size.is_multiple_of(4) {
        let words = size / 4;
        let ty = if words == 1 {
            LayoutType::Scalar(scalar)
        } else {
            LayoutType::Vector {
                scalar,
                count: words,
            }
        };
        return Some(ty);
    }
    while offset < size {
        let bytes = (size - offset).min(16);
        let words = bytes / 4;
        let ty = if bytes.is_multiple_of(4) && (1..=4).contains(&words) {
            if words == 1 {
                LayoutType::Scalar(scalar)
            } else {
                LayoutType::Vector {
                    scalar,
                    count: words,
                }
            }
        } else {
            LayoutType::Opaque {
                name: format!("reg{index}"),
                size: bytes,
            }
        };
        members.push(LayoutMember {
            name: format!("reg{index}"),
            offset,
            ty,
            origin: LayoutOrigin::Inferred,
        });
        offset += bytes;
        index += 1;
    }
    Some(LayoutType::Struct {
        name: name.to_owned(),
        members,
        size,
    })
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
    let mut bindings: Vec<HeapBindingInfo> = entries
        .into_values()
        .filter_map(|entry| {
            let (Some((heap, index)), Some(kind)) = (entry.origin, entry.kind) else {
                return None;
            };
            let layout = match kind {
                BindingKind::UniformBuffer => {
                    entry.size.and_then(|size| raw_layout("cbuffer", size))
                }
                BindingKind::StorageBuffer { .. } => {
                    entry.size.and_then(|stride| raw_layout("element", stride))
                }
                _ => None,
            };
            let name = match (heap, index) {
                (HeapKind::Resource, Some(index)) => format!("ResourceDescriptorHeap[{index}]"),
                (HeapKind::Resource, None) => "ResourceDescriptorHeap[]".to_owned(),
                (HeapKind::Sampler, Some(index)) => format!("SamplerDescriptorHeap[{index}]"),
                (HeapKind::Sampler, None) => "SamplerDescriptorHeap[]".to_owned(),
            };
            Some(HeapBindingInfo {
                heap,
                index,
                kind,
                name,
                size: entry.size,
                layout,
            })
        })
        .collect();
    bindings.sort_by(|left, right| {
        (left.heap, left.index, left.kind, &left.name, left.size).cmp(&(
            right.heap,
            right.index,
            right.kind,
            &right.name,
            right.size,
        ))
    });
    bindings.dedup();
    bindings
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
        assert_eq!(bindings[0].name, "ResourceDescriptorHeap[2]");
        assert!(bindings[0].layout.is_none());
        assert_eq!(bindings[1].name, "ResourceDescriptorHeap[7]");
        assert_eq!(
            bindings[1].layout,
            Some(LayoutType::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::UnsignedInt,
                    width: 32,
                },
                count: 4,
            })
        );
        assert_eq!(bindings[2].name, "SamplerDescriptorHeap[]");
        assert!(bindings[2].layout.is_none());
    }

    #[test]
    fn infers_incremental_layout_for_heap_constant_buffers() {
        let ir = r#"
  %1 = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 3, i1 false, i1 false)  ; CreateHandleFromHeap(index,samplerHeap,nonUniformIndex)
  %2 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %1, %dx.types.ResourceProperties { i32 13, i32 48 })  ; AnnotateHandle(res,props)
"#;
        let bindings = bindings(ir);
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].kind, BindingKind::UniformBuffer);
        assert_eq!(bindings[0].name, "ResourceDescriptorHeap[3]");
        let Some(LayoutType::Struct {
            name,
            size,
            members,
        }) = &bindings[0].layout
        else {
            panic!("expected inferred cbuffer layout: {:?}", bindings[0].layout);
        };
        assert_eq!(name, "cbuffer");
        assert_eq!(*size, 48);
        assert_eq!(members.len(), 3);
        assert_eq!(members[0].offset, 0);
        assert_eq!(members[2].offset, 32);
        assert!(
            members
                .iter()
                .all(|member| member.origin == LayoutOrigin::Inferred)
        );
    }
}
