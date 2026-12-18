use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};

use lampas_core::CallStack;
use pdb::{FallibleIterator, FileIndex, PDB, SymbolData};

use crate::Error;

const MAX_SEARCH_DEPTH: usize = 8;
const MAX_SEARCH_ENTRIES: usize = 16_384;

#[derive(Default)]
struct SymbolInfo {
    function: Option<String>,
    source: Option<(String, u32)>,
}

struct Candidate {
    start: u32,
    rank: u8,
    name: String,
}

struct LineHit {
    start: u32,
    file_index: FileIndex,
    line: u32,
}

struct PdbIndex {
    files: BTreeMap<String, PathBuf>,
}

impl PdbIndex {
    fn scan(roots: &[PathBuf]) -> Result<Self, Error> {
        let mut files = BTreeMap::new();
        for root in roots {
            let metadata = std::fs::metadata(root).map_err(|error| Error::StackSymbol {
                path: root.clone(),
                message: error.to_string(),
            })?;
            if metadata.is_file() {
                Self::insert(&mut files, root);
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
                        Self::insert(&mut files, &path);
                    } else if metadata.file_type().is_dir() {
                        queue.push_back((path, depth + 1));
                    }
                }
            }
        }
        Ok(Self { files })
    }

    fn insert(files: &mut BTreeMap<String, PathBuf>, path: &Path) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        let lower = name.to_ascii_lowercase();
        let Some(stem) = lower.strip_suffix(".pdb") else {
            return;
        };
        files
            .entry(stem.to_owned())
            .or_insert_with(|| path.to_path_buf());
    }

    fn find(&self, module: &str) -> Option<&Path> {
        let stem = Path::new(module)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(module)
            .to_ascii_lowercase();
        self.files.get(&stem).map(PathBuf::as_path)
    }
}

pub fn text(
    kind: &str,
    id: u32,
    stack: Option<&CallStack>,
    symbols: &[PathBuf],
) -> Result<String, Error> {
    let Some(stack) = stack.filter(|stack| !stack.is_empty()) else {
        return Err(Error::MissingStack {
            target: format!("{kind} {id}"),
        });
    };
    let resolved = resolve_stack(stack, symbols)?;
    let mut output = format!("{kind} {id} stack {}\n", stack.frames.len());
    for frame in &stack.frames {
        let _ = write!(output, "  {}+0x{:x}", frame.module, frame.offset);
        if let Some(info) = resolved
            .get(&frame.module)
            .and_then(|frames| frames.get(&frame.offset))
        {
            if let Some(function) = &info.function {
                let _ = write!(output, " symbol={}", crate::format::quote(function));
            }
            if let Some((file, line)) = &info.source {
                let _ = write!(
                    output,
                    " source={}",
                    crate::format::quote(&format!("{file}:{line}"))
                );
            }
        }
        output.push('\n');
    }
    Ok(output)
}

fn resolve_stack(
    stack: &CallStack,
    symbols: &[PathBuf],
) -> Result<BTreeMap<String, BTreeMap<u64, SymbolInfo>>, Error> {
    let mut resolved = BTreeMap::new();
    if symbols.is_empty() {
        return Ok(resolved);
    }
    let index = PdbIndex::scan(symbols)?;
    let mut modules: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    for frame in &stack.frames {
        modules
            .entry(frame.module.clone())
            .or_default()
            .insert(frame.offset);
    }
    for (module, offsets) in modules {
        let Some(path) = index.find(&module) else {
            continue;
        };
        let targets: Vec<u32> = offsets
            .iter()
            .filter_map(|offset| u32::try_from(*offset).ok())
            .collect();
        if targets.is_empty() {
            continue;
        }
        let found = resolve_pdb(path, &targets)?;
        if found.is_empty() {
            continue;
        }
        let entry = resolved.entry(module).or_insert_with(BTreeMap::new);
        for (offset, info) in found {
            entry.insert(u64::from(offset), info);
        }
    }
    Ok(resolved)
}

fn consider(
    targets: &[u32],
    floors: &mut [Option<Candidate>],
    covers: &mut [Option<Candidate>],
    start: u32,
    len: u32,
    rank: u8,
    name: &str,
) {
    for (index, &target) in targets.iter().enumerate() {
        if start > target {
            continue;
        }
        let better = |current: &Option<Candidate>| match current {
            None => true,
            Some(current) => {
                start > current.start || (start == current.start && rank > current.rank)
            }
        };
        if better(&floors[index]) {
            floors[index] = Some(Candidate {
                start,
                rank,
                name: name.to_owned(),
            });
        }
        if len > 0 && target < start.saturating_add(len) && better(&covers[index]) {
            covers[index] = Some(Candidate {
                start,
                rank,
                name: name.to_owned(),
            });
        }
    }
}

fn resolve_pdb(path: &Path, targets: &[u32]) -> Result<BTreeMap<u32, SymbolInfo>, Error> {
    let error = |error: pdb::Error| Error::StackSymbol {
        path: path.to_path_buf(),
        message: error.to_string(),
    };
    let file = File::open(path).map_err(|error| Error::StackSymbol {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let mut pdb = PDB::open(file).map_err(error)?;
    let address_map = pdb.address_map().map_err(error)?;
    let string_table = pdb.string_table().map_err(error)?;
    let mut floors: Vec<Option<Candidate>> = targets.iter().map(|_| None).collect();
    let mut covers: Vec<Option<Candidate>> = targets.iter().map(|_| None).collect();
    let mut lines: Vec<Option<(u32, String, u32)>> = targets.iter().map(|_| None).collect();

    let global = pdb.global_symbols().map_err(error)?;
    let mut global_symbols = global.iter();
    while let Some(symbol) = global_symbols.next().map_err(error)? {
        let Ok(data) = symbol.parse() else {
            continue;
        };
        match data {
            SymbolData::Procedure(procedure) => {
                if let Some(rva) = procedure.offset.to_rva(&address_map) {
                    consider(
                        targets,
                        &mut floors,
                        &mut covers,
                        rva.0,
                        procedure.len,
                        2,
                        &procedure.name.to_string(),
                    );
                }
            }
            SymbolData::Public(public) if public.function || public.code => {
                if let Some(rva) = public.offset.to_rva(&address_map) {
                    consider(
                        targets,
                        &mut floors,
                        &mut covers,
                        rva.0,
                        0,
                        1,
                        &public.name.to_string(),
                    );
                }
            }
            _ => {}
        }
    }

    let dbi = pdb.debug_information().map_err(error)?;
    let mut modules = dbi.modules().map_err(error)?;
    while let Some(module) = modules.next().map_err(error)? {
        let Some(info) = pdb.module_info(&module).map_err(error)? else {
            continue;
        };
        let mut symbols = info.symbols().map_err(error)?;
        while let Some(symbol) = symbols.next().map_err(error)? {
            let Ok(data) = symbol.parse() else {
                continue;
            };
            if let SymbolData::Procedure(procedure) = data
                && let Some(rva) = procedure.offset.to_rva(&address_map)
            {
                consider(
                    targets,
                    &mut floors,
                    &mut covers,
                    rva.0,
                    procedure.len,
                    2,
                    &procedure.name.to_string(),
                );
            }
        }
        let Ok(line_program) = info.line_program() else {
            continue;
        };
        let mut module_lines: Vec<Option<LineHit>> = targets.iter().map(|_| None).collect();
        {
            let mut iterator = line_program.lines();
            while let Ok(Some(line)) = iterator.next() {
                if line.line_start == 0 {
                    continue;
                }
                let Some(rva) = line.offset.to_rva(&address_map) else {
                    continue;
                };
                let start = rva.0;
                let end = line.length.map(|length| start.saturating_add(length));
                for (index, &target) in targets.iter().enumerate() {
                    if start > target {
                        continue;
                    }
                    if end.is_some_and(|end| target >= end) {
                        continue;
                    }
                    if module_lines[index]
                        .as_ref()
                        .is_none_or(|current| start > current.start)
                    {
                        module_lines[index] = Some(LineHit {
                            start,
                            file_index: line.file_index,
                            line: line.line_start,
                        });
                    }
                }
            }
        }
        for (index, hit) in module_lines.into_iter().enumerate() {
            let Some(hit) = hit else {
                continue;
            };
            if lines[index]
                .as_ref()
                .is_some_and(|existing| existing.0 > hit.start)
            {
                continue;
            }
            let Ok(file_info) = line_program.get_file_info(hit.file_index) else {
                continue;
            };
            let Ok(name) = file_info.name.to_string_lossy(&string_table) else {
                continue;
            };
            lines[index] = Some((hit.start, name.into_owned(), hit.line));
        }
    }

    let mut resolved = BTreeMap::new();
    for (index, &target) in targets.iter().enumerate() {
        let mut info = SymbolInfo::default();
        if let Some(candidate) = covers[index].take().or_else(|| floors[index].take()) {
            info.function = Some(candidate.name);
        }
        if let Some((_, file, line)) = lines[index].take() {
            info.source = Some((file, line));
        }
        if info.function.is_some() || info.source.is_some() {
            resolved.insert(target, info);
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
        let output = text("event", 1, Some(&stack), &[symbols]).unwrap();
        assert!(output.starts_with("event 1 stack 2\n"), "{output}");
        assert!(
            output.contains("  dxbc_debug.exe+0xa8 symbol=main source="),
            "{output}"
        );
        assert!(output.contains("dxbc_debug_probe.hlsl:24"), "{output}");
        assert!(output.contains("  missing.exe+0x1200\n"), "{output}");
    }
}
