use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use crate::debug::ShaderDebugInfo;
use crate::dxbc::reflect::{self as dxbc, Reflection};
use crate::dxbc::spdb::{self, LineTable};
use crate::dxil::pdb;
use crate::dxil::reflect as dxil;
use crate::error::Result;
use crate::layout::{LayoutMember, LayoutType};
use crate::reflect::ShaderStage;

const NESTED_SEARCH_DEPTH: usize = 8;
const NESTED_SEARCH_ENTRIES: usize = 8_192;

fn base_reflection(bytecode: &[u8], stage: ShaderStage) -> Result<Option<Reflection>> {
    let reflection = match dxbc::reflection(bytecode)? {
        Some(reflection) => Some(reflection),
        None => dxil::reflection(bytecode)?,
    };
    Ok(reflection.map(|mut reflection| {
        reflection.stage = stage;
        reflection
    }))
}

fn layout_needs_debug(layout: &LayoutType) -> bool {
    match layout {
        LayoutType::Struct { members, .. } => members.iter().any(member_needs_debug),
        LayoutType::Array { element, .. } => layout_needs_debug(element),
        LayoutType::Padded { inner, .. } => layout_needs_debug(inner),
        LayoutType::Scalar(_)
        | LayoutType::Vector { .. }
        | LayoutType::BlockScaled { .. }
        | LayoutType::Matrix { .. }
        | LayoutType::Opaque { .. } => false,
    }
}

fn member_needs_debug(member: &LayoutMember) -> bool {
    member.origin.is_inferred() || layout_needs_debug(&member.ty)
}

fn needs_debug(bytecode: &[u8], reflection: Option<&Reflection>) -> bool {
    if crate::dxbc::is_container(bytecode) && !dxbc::has_rdef(bytecode) {
        return true;
    }
    let Some(reflection) = reflection else {
        return true;
    };
    reflection
        .constant_buffers
        .iter()
        .any(|buffer| layout_needs_debug(&buffer.layout))
        || reflection
            .bindings
            .iter()
            .filter_map(|binding| binding.layout.as_ref())
            .any(layout_needs_debug)
}

fn basename(path: &str) -> Option<&str> {
    path.rsplit(['/', '\\']).find(|part| !part.is_empty())
}

fn native_path(path: &str) -> PathBuf {
    path.chars()
        .map(|character| {
            if character == '\\' {
                std::path::MAIN_SEPARATOR
            } else {
                character
            }
        })
        .collect::<String>()
        .into()
}

fn nested_file(root: &Path, name: &str) -> Option<PathBuf> {
    let mut queue = VecDeque::from([(root.to_path_buf(), 0usize)]);
    let mut visited = 0usize;
    while let Some((directory, depth)) = queue.pop_front() {
        if depth >= NESTED_SEARCH_DEPTH {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            visited = visited.saturating_add(1);
            if visited > NESTED_SEARCH_ENTRIES {
                return None;
            }
            let Ok(metadata) = path.symlink_metadata() else {
                continue;
            };
            if metadata.file_type().is_file() {
                if path
                    .file_name()
                    .and_then(|candidate| candidate.to_str())
                    .is_some_and(|candidate| candidate.eq_ignore_ascii_case(name))
                {
                    return Some(path);
                }
            } else if metadata.file_type().is_dir() {
                queue.push_back((path, depth + 1));
            }
        }
    }
    None
}

pub fn find_debug_file(declared: &str, search_roots: &[PathBuf]) -> Option<PathBuf> {
    let original = Path::new(declared);
    if original.is_absolute() && original.is_file() {
        return Some(original.to_path_buf());
    }
    if let Some(name) = basename(declared) {
        for root in search_roots {
            if !root.is_dir() {
                continue;
            }
            let beside = root.join(name);
            if beside.is_file() {
                return Some(beside);
            }
            if !original.is_absolute() {
                let relative = root.join(native_path(declared));
                if relative.is_file() {
                    return Some(relative);
                }
            }
            if let Some(found) = nested_file(root, name) {
                return Some(found);
            }
        }
    }
    if original.is_file() {
        return Some(original.to_path_buf());
    }
    if let Some(name) = basename(declared) {
        let local = Path::new(name);
        if local.is_file() {
            return Some(local.to_path_buf());
        }
    }
    None
}

fn resolve_debug_bytes<'a>(
    declared: &str,
    files: &[(&str, &'a [u8])],
    search_roots: &[PathBuf],
) -> Option<Cow<'a, [u8]>> {
    if let Some((_, data)) = files.iter().find(|(path, _)| *path == declared) {
        return Some(Cow::Borrowed(data));
    }
    let name = basename(declared)?;
    if let Some((_, data)) = files.iter().find(|(path, _)| {
        basename(path).is_some_and(|candidate| candidate.eq_ignore_ascii_case(name))
    }) {
        return Some(Cow::Borrowed(data));
    }
    let path = find_debug_file(declared, search_roots)?;
    std::fs::read(path).ok().map(Cow::Owned)
}

pub fn debug_path(bytecode: &[u8]) -> Option<String> {
    pdb::debug_path(bytecode)
}

fn merge(base: Option<Reflection>, debug: Reflection, stage: ShaderStage) -> Reflection {
    let Some(mut base) = base else {
        let mut debug = debug;
        for buffer in &mut debug.constant_buffers {
            if buffer.name.is_empty() {
                buffer.name = format!("cb{}", buffer.register);
            }
            let extent = buffer.layout.size();
            spdb::fit_cbuffer_layout(&mut buffer.layout, extent);
            if let LayoutType::Struct { name, .. } = &mut buffer.layout
                && name.is_empty()
            {
                *name = buffer.name.clone();
            }
        }
        for binding in &mut debug.bindings {
            if binding.kind == crate::BindingKind::UniformBuffer
                && let Some(buffer) = debug.constant_buffers.iter().find(|buffer| {
                    buffer.space == binding.space && buffer.register == binding.register
                })
            {
                binding.layout = Some(buffer.layout.clone());
            }
        }
        debug.stage = stage;
        return debug;
    };
    for debug_buffer in &debug.constant_buffers {
        let target = base.constant_buffers.iter_mut().find(|buffer| {
            buffer.space == debug_buffer.space && buffer.register == debug_buffer.register
        });
        match target {
            Some(buffer) => {
                let extent = buffer.layout.size();
                if !debug_buffer.name.is_empty() {
                    buffer.name = debug_buffer.name.clone();
                } else if buffer.name.is_empty() {
                    buffer.name = format!("cb{}", debug_buffer.register);
                }
                let mut layout = debug_buffer.layout.clone();
                spdb::fit_cbuffer_layout(&mut layout, extent);
                if let LayoutType::Struct { name, .. } = &mut layout
                    && (name.is_empty() || debug_buffer.name.is_empty())
                {
                    *name = buffer.name.clone();
                }
                buffer.layout = layout;
            }
            None => {
                let mut debug_buffer = debug_buffer.clone();
                if debug_buffer.name.is_empty() {
                    debug_buffer.name = format!("cb{}", debug_buffer.register);
                }
                let extent = debug_buffer.layout.size();
                spdb::fit_cbuffer_layout(&mut debug_buffer.layout, extent);
                if let LayoutType::Struct { name, .. } = &mut debug_buffer.layout
                    && name.is_empty()
                {
                    *name = debug_buffer.name.clone();
                }
                base.constant_buffers.push(debug_buffer);
            }
        }
    }
    if base.constant_buffers.is_empty() {
        base.constant_buffers = debug.constant_buffers;
    }
    for binding in &mut base.bindings {
        if let Some(debug_binding) = debug.bindings.iter().find(|candidate| {
            candidate.space == binding.space
                && candidate.register == binding.register
                && candidate.kind == binding.kind
        }) && !debug_binding.name.is_empty()
        {
            binding.name = debug_binding.name.clone();
        }
    }
    for binding in &mut base.bindings {
        if let Some(debug_binding) = debug.bindings.iter().find(|candidate| {
            candidate.space == binding.space
                && candidate.register == binding.register
                && candidate.kind == binding.kind
                && candidate.layout.is_some()
        }) {
            binding.layout = debug_binding.layout.clone();
        }
    }
    if base.bindings.is_empty() {
        base.bindings = debug.bindings;
    }
    if base.linalg_matrices.is_empty() {
        base.linalg_matrices = debug.linalg_matrices;
    }
    if base.shader_model.is_none() {
        base.shader_model = debug.shader_model;
    }
    if base.features.is_empty() {
        base.features = debug.features;
    }
    if base.entries.is_empty() {
        base.entries = debug.entries;
    } else {
        for entry in &mut base.entries {
            let Some(debug_entry) = debug
                .entries
                .iter()
                .find(|candidate| candidate.name == entry.name)
            else {
                continue;
            };
            if entry.shader_kind.is_none() {
                entry.shader_kind = debug_entry.shader_kind;
            }
            if entry.num_threads.is_none() {
                entry.num_threads = debug_entry.num_threads;
            }
            if entry.group_shared_limit.is_none() {
                entry.group_shared_limit = debug_entry.group_shared_limit;
            }
            if entry.group_shared_bytes.is_none() {
                entry.group_shared_bytes = debug_entry.group_shared_bytes;
            }
        }
    }
    for binding in &mut base.bindings {
        if binding.kind == crate::BindingKind::UniformBuffer
            && let Some(buffer) = base
                .constant_buffers
                .iter()
                .find(|buffer| buffer.space == binding.space && buffer.register == binding.register)
        {
            binding.layout = Some(buffer.layout.clone());
        }
    }
    base.stage = stage;
    base
}

pub fn reflection(bytecode: &[u8], stage: ShaderStage) -> Result<Option<Reflection>> {
    reflection_with_search_path(bytecode, stage, None)
}

pub fn reflection_with_search_path(
    bytecode: &[u8],
    stage: ShaderStage,
    search_root: Option<&Path>,
) -> Result<Option<Reflection>> {
    let roots: Vec<PathBuf> = search_root
        .map(|root| vec![root.to_path_buf()])
        .unwrap_or_default();
    reflection_with_debug(bytecode, stage, &[], &roots)
}

pub fn reflection_with_debug(
    bytecode: &[u8],
    stage: ShaderStage,
    files: &[(&str, &[u8])],
    search_roots: &[PathBuf],
) -> Result<Option<Reflection>> {
    let base = base_reflection(bytecode, stage)?;
    if !needs_debug(bytecode, base.as_ref()) {
        return Ok(base);
    }
    if let Some(chunk) = dxbc::container_chunk(bytecode, b"SPDB")
        && let Ok(Some(debug)) = spdb::reflection(chunk, stage)
    {
        return Ok(Some(merge(base, debug, stage)));
    }
    let Some(path) = pdb::debug_path(bytecode) else {
        return Ok(base);
    };
    let Some(bytes) = resolve_debug_bytes(&path, files, search_roots) else {
        return Ok(base);
    };
    match reflection_with_pdb(bytecode, stage, &bytes) {
        Ok(reflection) => Ok(reflection.or(base)),
        Err(_) => Ok(base),
    }
}

pub fn library_reflection_with_debug(
    bytecode: &[u8],
    stage: ShaderStage,
    files: &[(&str, &[u8])],
    search_roots: &[PathBuf],
) -> Result<Option<dxil::LibraryReflection>> {
    let Some(mut library) = dxil::library_reflection(bytecode, stage)? else {
        return Ok(None);
    };
    let Some(path) = pdb::debug_path(bytecode) else {
        return Ok(Some(library));
    };
    let Some(bytes) = resolve_debug_bytes(&path, files, search_roots) else {
        return Ok(Some(library));
    };
    if let Some(container) = pdb::debug_container(&bytes)
        && let Some(debug) = dxil::debug_reflection(&container, stage)?
    {
        library.reflection = merge(Some(library.reflection), debug, stage);
    }
    Ok(Some(library))
}

pub fn reflection_with_pdb(
    bytecode: &[u8],
    stage: ShaderStage,
    pdb_bytes: &[u8],
) -> Result<Option<Reflection>> {
    let base = base_reflection(bytecode, stage)?;
    if let Some(container) = pdb::debug_container(pdb_bytes)
        && let Some(debug) = dxil::debug_reflection(&container, stage)?
    {
        return Ok(Some(merge(base, debug, stage)));
    }
    if let Some(debug) = spdb::reflection(pdb_bytes, stage)? {
        return Ok(Some(merge(base, debug, stage)));
    }
    Ok(base)
}

fn resolve_pdb_bytes(
    bytecode: &[u8],
    files: &[(&str, &[u8])],
    search_roots: &[PathBuf],
) -> Option<Vec<u8>> {
    if let Some(chunk) = crate::dxbc::reflect::container_chunk(bytecode, b"SPDB") {
        return Some(chunk.to_vec());
    }
    let path = pdb::debug_path(bytecode)?;
    resolve_debug_bytes(&path, files, search_roots).map(Cow::into_owned)
}

pub fn debug_line_table(
    bytecode: &[u8],
    files: &[(&str, &[u8])],
    search_roots: &[PathBuf],
) -> Option<LineTable> {
    let bytes = resolve_pdb_bytes(bytecode, files, search_roots)?;
    LineTable::parse(&bytes)
}

pub fn debug_info(
    bytecode: &[u8],
    files: &[(&str, &[u8])],
    search_roots: &[PathBuf],
) -> Option<ShaderDebugInfo> {
    debug_line_table(bytecode, files, search_roots).map(|table| table.debug_info())
}

#[cfg(test)]
mod tests {
    use super::{find_debug_file, reflection_with_debug};
    use crate::reflect::ShaderStage;
    use std::path::PathBuf;

    const STRIPPED: &[u8] = include_bytes!("../tests/fixtures/dxbc_debug_stripped.cso");
    const PDB: &[u8] = include_bytes!("../tests/fixtures/dxbc_debug.pdb");

    #[test]
    fn finds_pdb_by_basename_relative_path_and_nested_directory() {
        let root = std::env::temp_dir().join(format!("lampas-pdb-resolve-{}", std::process::id()));
        let nested = root.join("shaders").join("deep");
        std::fs::create_dir_all(&nested).unwrap();
        let file = root.join("frame.pdb");
        std::fs::write(&file, b"pdb").unwrap();
        let nested_file = nested.join("nested.pdb");
        std::fs::write(&nested_file, b"pdb").unwrap();
        let foreign = format!("C:{}build{}shaders{}frame.pdb", '\\', '\\', '\\');
        assert_eq!(
            find_debug_file(&foreign, std::slice::from_ref(&root)),
            Some(file.clone())
        );
        assert_eq!(
            find_debug_file("/build/shaders/frame.pdb", std::slice::from_ref(&root)),
            Some(file)
        );
        assert_eq!(
            find_debug_file("shaders\\nested.pdb", std::slice::from_ref(&root)),
            Some(nested_file)
        );
        let _ = std::fs::remove_dir_all(PathBuf::from(&root));
    }

    #[test]
    fn embedded_debug_file_restores_reflection_without_sidecar() {
        let name = super::debug_path(STRIPPED).expect("debug path");
        let restored = reflection_with_debug(STRIPPED, ShaderStage::Fragment, &[(&name, PDB)], &[])
            .expect("embedded reflection parses")
            .expect("reflection is present");
        assert!(restored.constant_buffers.iter().any(|buffer| {
            buffer
                .layout
                .members()
                .iter()
                .any(|member| member.name == "world")
        }));
    }
}
