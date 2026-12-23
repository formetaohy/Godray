use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use godray_shader::dxbc::reflect::Reflection;
use godray_shader::reflect::ShaderStage;

pub struct DebugSearch<'a> {
    files: Vec<(&'a str, &'a [u8])>,
    roots: Vec<PathBuf>,
}

impl<'a> DebugSearch<'a> {
    pub fn new(
        capture_path: &Path,
        files: &'a BTreeMap<String, Vec<u8>>,
        extra_roots: &[PathBuf],
    ) -> Self {
        let mut roots = Vec::new();
        if let Some(parent) = capture_path.parent()
            && !parent.as_os_str().is_empty()
        {
            roots.push(parent.to_path_buf());
        }
        for root in extra_roots {
            if !root.as_os_str().is_empty() && !roots.contains(root) {
                roots.push(root.clone());
            }
        }
        Self {
            files: files
                .iter()
                .map(|(path, data)| (path.as_str(), data.as_slice()))
                .collect(),
            roots,
        }
    }

    pub fn reflect(
        &self,
        bytecode: &[u8],
        stage: ShaderStage,
    ) -> Result<Option<Reflection>, String> {
        godray_shader::direct3d::reflection_with_debug(bytecode, stage, &self.files, &self.roots)
            .map_err(|error| error.to_string())
    }

    pub fn library_reflection(
        &self,
        bytecode: &[u8],
        stage: ShaderStage,
    ) -> Result<Option<godray_shader::dxil::reflect::LibraryReflection>, String> {
        godray_shader::direct3d::library_reflection_with_debug(
            bytecode,
            stage,
            &self.files,
            &self.roots,
        )
        .map_err(|error| error.to_string())
    }
}
