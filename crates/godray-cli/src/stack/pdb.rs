use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use pdb::{FallibleIterator, FileIndex, PDB, SymbolData};

use super::SymbolInfo;
use crate::Error;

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

#[derive(Default)]
pub(super) struct PdbIndex {
    files: BTreeMap<String, PathBuf>,
}

impl PdbIndex {
    pub(super) fn insert(&mut self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        let Some(stem) = lower.strip_suffix(".pdb") else {
            return false;
        };
        self.files
            .entry(stem.to_owned())
            .or_insert_with(|| path.to_path_buf());
        true
    }

    pub(super) fn find(&self, module: &str) -> Option<&Path> {
        let stem = Path::new(module)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(module)
            .to_ascii_lowercase();
        self.files.get(&stem).map(PathBuf::as_path)
    }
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

pub(super) fn resolve(path: &Path, targets: &[u32]) -> Result<BTreeMap<u32, SymbolInfo>, Error> {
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
