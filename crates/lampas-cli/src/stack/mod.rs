use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lampas_core::CallStack;

use crate::Error;

mod object;
mod pdb;

const MAX_SEARCH_DEPTH: usize = 8;
const MAX_SEARCH_ENTRIES: usize = 16_384;

#[derive(Default)]
pub(super) struct SymbolInfo {
    pub function: Option<String>,
    pub source: Option<(String, u32)>,
}

impl SymbolInfo {
    fn merge(&mut self, other: SymbolInfo) {
        if self.function.is_none() {
            self.function = other.function;
        }
        if self.source.is_none() {
            self.source = other.source;
        }
    }
}

#[derive(Default)]
struct SymbolIndex {
    pdb: pdb::PdbIndex,
    objects: object::ObjectIndex,
}

impl SymbolIndex {
    fn scan(roots: &[PathBuf]) -> Result<Self, Error> {
        let mut index = Self::default();
        for root in roots {
            let metadata = std::fs::metadata(root).map_err(|error| Error::StackSymbol {
                path: root.clone(),
                message: error.to_string(),
            })?;
            if metadata.is_file() {
                if let Err(error) = index.insert(root) {
                    return Err(Error::StackSymbol {
                        path: root.clone(),
                        message: error.to_string(),
                    });
                }
                continue;
            }
            let mut queue = VecDeque::from([(root.clone(), 0usize)]);
            let mut visited = 0usize;
            while let Some((directory, depth)) = queue.pop_front() {
                if depth > MAX_SEARCH_DEPTH || visited > MAX_SEARCH_ENTRIES {
                    continue;
                }
                let entries = match std::fs::read_dir(&directory) {
                    Ok(entries) => entries,
                    Err(error) if depth == 0 => {
                        return Err(Error::StackSymbol {
                            path: directory,
                            message: error.to_string(),
                        });
                    }
                    Err(_) => continue,
                };
                let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
                paths.sort();
                for path in paths {
                    visited += 1;
                    if visited > MAX_SEARCH_ENTRIES {
                        break;
                    }
                    let Ok(metadata) = path.symlink_metadata() else {
                        continue;
                    };
                    if metadata.file_type().is_file() {
                        let _ = index.insert(&path);
                    } else if metadata.file_type().is_dir() {
                        queue.push_back((path, depth + 1));
                    }
                }
            }
        }
        Ok(index)
    }

    fn insert(&mut self, path: &Path) -> std::io::Result<()> {
        if self.pdb.insert(path) {
            return Ok(());
        }
        self.objects.insert(path)
    }
}

pub fn view(
    kind: &str,
    id: u32,
    stack: Option<&CallStack>,
    symbols: &[PathBuf],
) -> Result<lampas_query::view::StackView, Error> {
    let Some(stack) = stack.filter(|stack| !stack.is_empty()) else {
        return Err(Error::MissingStack {
            target: format!("{kind} {id}"),
        });
    };
    let resolved = resolve_stack(stack, symbols)?;
    let mut view = lampas_query::view::StackView::new(kind, id);
    for frame in &stack.frames {
        let info = resolved
            .get(&frame.module)
            .and_then(|frames| frames.get(&frame.offset));
        view.push(
            &frame.module,
            frame.offset,
            info.and_then(|info| info.function.clone()),
            info.and_then(|info| info.source.clone()),
        );
    }
    Ok(view)
}

pub fn text(
    kind: &str,
    id: u32,
    stack: Option<&CallStack>,
    symbols: &[PathBuf],
) -> Result<String, Error> {
    let view = view(kind, id, stack, symbols)?;
    let mut output = format!("{} {} stack {}\n", view.kind, view.id, view.frames.len());
    for frame in &view.frames {
        let _ = write!(output, "  {}+0x{:x}", frame.module, frame.offset);
        if let Some(function) = &frame.function {
            let _ = write!(output, " symbol={}", crate::format::quote(function));
        }
        if let (Some(file), Some(line)) = (&frame.file, frame.line) {
            let _ = write!(
                output,
                " source={}",
                crate::format::quote(&format!("{file}:{line}"))
            );
        }
        output.push('\n');
    }
    Ok(output)
}

pub fn json(
    kind: &str,
    id: u32,
    stack: Option<&CallStack>,
    symbols: &[PathBuf],
) -> Result<String, Error> {
    crate::output::json(&view(kind, id, stack, symbols)?)
}

pub fn output(
    kind: &str,
    id: u32,
    stack: Option<&CallStack>,
    symbols: &[PathBuf],
    json_output: bool,
) -> Result<String, Error> {
    if json_output {
        json(kind, id, stack, symbols)
    } else {
        text(kind, id, stack, symbols)
    }
}

fn resolve_stack(
    stack: &CallStack,
    symbols: &[PathBuf],
) -> Result<BTreeMap<String, BTreeMap<u64, SymbolInfo>>, Error> {
    let mut resolved = BTreeMap::new();
    if symbols.is_empty() {
        return Ok(resolved);
    }
    let index = SymbolIndex::scan(symbols)?;
    let mut modules: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    for frame in &stack.frames {
        modules
            .entry(frame.module.clone())
            .or_default()
            .insert(frame.offset);
    }
    for (module, offsets) in modules {
        let offsets: Vec<u64> = offsets.into_iter().collect();
        let mut found: BTreeMap<u64, SymbolInfo> = BTreeMap::new();
        if let Some(path) = index.pdb.find(&module) {
            let targets: Vec<u32> = offsets
                .iter()
                .filter_map(|offset| u32::try_from(*offset).ok())
                .collect();
            if !targets.is_empty() {
                for (offset, info) in pdb::resolve(path, &targets)? {
                    found.entry(u64::from(offset)).or_default().merge(info);
                }
            }
        }
        let paths = index.objects.find(&module);
        if !paths.is_empty() {
            for (offset, info) in object::resolve(&paths, &offsets)? {
                found.entry(offset).or_default().merge(info);
            }
        }
        if !found.is_empty() {
            resolved.insert(module, found);
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::StackFrame;

    #[test]
    fn stack_resolves_module_pdb_symbol_and_source() {
        let symbols = Path::new(env!("CARGO_MANIFEST_DIR")).join("../lampas-shader/tests/fixtures");
        let stack = CallStack {
            frames: vec![
                StackFrame {
                    module: "dxbc_debug.exe".to_owned(),
                    offset: 0xa8,
                },
                StackFrame {
                    module: "missing.exe".to_owned(),
                    offset: 0x1200,
                },
            ],
        };
        let output = text("event", 1, Some(&stack), std::slice::from_ref(&symbols)).unwrap();
        assert!(output.starts_with("event 1 stack 2\n"), "{output}");
        assert!(
            output.contains("  dxbc_debug.exe+0xa8 symbol=main source="),
            "{output}"
        );
        assert!(output.contains("dxbc_debug_probe.hlsl:24"), "{output}");
        assert!(output.contains("  missing.exe+0x1200\n"), "{output}");
        let json = json("event", 1, Some(&stack), &[symbols]).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["kind"], "event");
        assert_eq!(parsed["id"], 1);
        assert_eq!(parsed["frames"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["frames"][0]["module"], "dxbc_debug.exe");
        assert_eq!(parsed["frames"][0]["offset"], 0xa8);
        assert_eq!(parsed["frames"][0]["function"], "main");
        assert!(parsed["frames"][0]["file"].is_string());
        assert!(parsed["frames"][0]["line"].as_u64().is_some());
        assert_eq!(parsed["frames"][1]["module"], "missing.exe");
        assert!(parsed["frames"][1]["function"].is_null());
        assert!(parsed["frames"][1]["file"].is_null());
    }

    fn fixture_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stack")
    }

    #[test]
    fn stack_resolves_elf_dwarf_symbol_and_source() {
        let stack = CallStack {
            frames: vec![
                StackFrame {
                    module: "probe_elf".to_owned(),
                    offset: 0x1310,
                },
                StackFrame {
                    module: "probe_elf".to_owned(),
                    offset: 0x2000,
                },
            ],
        };
        let output = text("event", 7, Some(&stack), &[fixture_dir()]).unwrap();
        assert!(
            output.contains("probe_elf+0x1310 symbol=probe_marker source="),
            "{output}"
        );
        assert!(output.contains("probe.rs:6"), "{output}");
        assert!(output.contains("  probe_elf+0x2000\n"), "{output}");
    }

    #[test]
    fn stack_resolves_macho_dwarf_symbol_and_source_relative_to_image_base() {
        let symbols = fixture_dir().join("probe_macho");
        let stack = CallStack {
            frames: vec![
                StackFrame {
                    module: "probe_macho".to_owned(),
                    offset: 0x10,
                },
                StackFrame {
                    module: "probe_macho".to_owned(),
                    offset: 0x0,
                },
            ],
        };
        let output = text("event", 8, Some(&stack), &[symbols]).unwrap();
        assert!(
            output.contains("probe_macho+0x10 symbol=probe_marker source=/work/probe.c:9"),
            "{output}"
        );
        assert!(
            output.contains("probe_macho+0x0 symbol=probe_marker source=/work/probe.c:7"),
            "{output}"
        );
    }
}
