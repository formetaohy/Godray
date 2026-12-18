use std::path::{Path, PathBuf};

use crate::dxbc::reflect::{self as dxbc, Reflection};
use crate::dxbc::spdb;
use crate::dxil::pdb;
use crate::dxil::reflect as dxil;
use crate::error::Result;
use crate::layout::{LayoutMember, LayoutType};
use crate::reflect::ShaderStage;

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

fn resolve_pdb(path: &str, search_root: Option<&Path>) -> Option<PathBuf> {
    let original = Path::new(path);
    if original.is_absolute() && original.is_file() {
        return Some(original.to_path_buf());
    }
    if let Some(root) = search_root {
        if let Some(name) = basename(path) {
            let beside = root.join(name);
            if beside.is_file() {
                return Some(beside);
            }
        }
        let relative = root.join(native_path(path));
        if relative.is_file() {
            return Some(relative);
        }
    }
    if original.is_file() {
        return Some(original.to_path_buf());
    }
    if let Some(name) = basename(path) {
        let local = Path::new(name);
        if local.is_file() {
            return Some(local.to_path_buf());
        }
    }
    None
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
    if base.bindings.is_empty() {
        base.bindings = debug.bindings;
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
    let Some(path) = resolve_pdb(&path, search_root) else {
        return Ok(base);
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(base);
    };
    match reflection_with_pdb(bytecode, stage, &bytes) {
        Ok(reflection) => Ok(reflection.or(base)),
        Err(_) => Ok(base),
    }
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

#[cfg(test)]
mod tests {
    use super::resolve_pdb;
    use std::path::PathBuf;

    #[test]
    fn resolves_pdb_by_basename_and_relative_path_across_platforms() {
        let root = std::env::temp_dir().join(format!("lampas-pdb-resolve-{}", std::process::id()));
        let nested = root.join("shaders");
        std::fs::create_dir_all(&nested).unwrap();
        let file = root.join("frame.pdb");
        std::fs::write(&file, b"pdb").unwrap();
        let nested_file = nested.join("nested.pdb");
        std::fs::write(&nested_file, b"pdb").unwrap();
        let foreign = format!("C:{}build{}shaders{}frame.pdb", '\\', '\\', '\\');
        assert_eq!(resolve_pdb(&foreign, Some(&root)), Some(file.clone()));
        assert_eq!(
            resolve_pdb("/build/shaders/frame.pdb", Some(&root)),
            Some(file)
        );
        assert_eq!(
            resolve_pdb("shaders\\nested.pdb", Some(&root)),
            Some(nested_file)
        );
        let _ = std::fs::remove_dir_all(PathBuf::from(&root));
    }
}
