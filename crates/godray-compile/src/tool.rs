use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Error;

static SCRATCH_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Scratch {
    path: PathBuf,
}

impl Scratch {
    pub(crate) fn new(tag: &str) -> Result<Self, Error> {
        let path = std::env::temp_dir().join(format!(
            "godray-compile-{tag}-{}-{}",
            std::process::id(),
            SCRATCH_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(crate) fn tool_file_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

fn sdk_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for variable in ["VULKAN_SDK", "VK_SDK_PATH"] {
        if let Ok(root) = std::env::var(variable)
            && !root.is_empty()
        {
            roots.push(PathBuf::from(root));
        }
    }
    roots
}

pub(crate) fn find_tool(name: &str) -> Option<PathBuf> {
    if let Some(found) = godray_environment::find_executable(name) {
        return Some(found);
    }
    let file_name = tool_file_name(name);
    for root in sdk_roots() {
        for directory in ["bin", "Bin"] {
            let candidate = root.join(directory).join(&file_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub(crate) fn searched_tool_locations() -> String {
    let mut locations = vec!["PATH".to_owned()];
    for variable in ["VULKAN_SDK", "VK_SDK_PATH"] {
        let root = std::env::var(variable)
            .ok()
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        match root {
            Some(root) => {
                for directory in ["bin", "Bin"] {
                    locations.push(root.join(directory).display().to_string());
                }
            }
            None => {
                locations.push(format!("{variable}/bin"));
            }
        }
    }
    locations.join(", ")
}
