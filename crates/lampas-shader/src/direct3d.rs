use std::path::{Path, PathBuf};

use crate::dxbc::reflect::{self as dxbc, Reflection};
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

fn needs_debug(reflection: Option<&Reflection>) -> bool {
    let Some(reflection) = reflection else {
        return true;
    };
    reflection
        .constant_buffers
        .iter()
        .any(|buffer| layout_needs_debug(&buffer.layout))
}

fn resolve_pdb(path: &str, search_root: Option<&Path>) -> Option<PathBuf> {
    let path = Path::new(path);
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    if let Some(root) = search_root {
        let candidate = root.join(path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    path.is_file().then(|| path.to_path_buf())
}

fn merge(base: Option<Reflection>, debug: Reflection, stage: ShaderStage) -> Reflection {
    let Some(mut base) = base else {
        let mut debug = debug;
        debug.stage = stage;
        return debug;
    };
    for debug_buffer in &debug.constant_buffers {
        let target = base.constant_buffers.iter_mut().find(|buffer| {
            buffer.space == debug_buffer.space && buffer.register == debug_buffer.register
        });
        match target {
            Some(buffer) => {
                if !debug_buffer.name.is_empty() {
                    buffer.name = debug_buffer.name.clone();
                }
                buffer.layout = debug_buffer.layout.clone();
            }
            None => base.constant_buffers.push(debug_buffer.clone()),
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
    if !needs_debug(base.as_ref()) {
        return Ok(base);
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
    let Some(container) = pdb::debug_container(pdb_bytes) else {
        return Ok(base);
    };
    let Some(debug) = dxil::debug_reflection(&container, stage)? else {
        return Ok(base);
    };
    Ok(Some(merge(base, debug, stage)))
}
