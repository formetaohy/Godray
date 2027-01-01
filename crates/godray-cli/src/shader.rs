use std::path::Path;

use godray_core::ObjectId;
use godray_model::vulkan::Object;
use godray_shader::Disassembly;
use godray_vulkan::frame::Capture;

use crate::Error;

pub fn disassemble_all(capture: &Capture, directory: &Path, force: bool) -> Result<usize, Error> {
    std::fs::create_dir_all(directory)?;
    let mut written = 0;
    for entry in capture.objects.iter() {
        let words = match &entry.object {
            Object::Shader(shader) => shader.code.clone(),
            Object::ShaderObject(object) => {
                let Some(words) = godray_query::adapter::vulkan::shader_object_words(object) else {
                    continue;
                };
                words
            }
            _ => continue,
        };
        let disassembly = Disassembly::parse(&words).map_err(|source| Error::Shader {
            id: entry.id.raw(),
            source,
        })?;
        let path = directory.join(format!("shader-{}.spvasm", entry.id));
        crate::content::write_file(&path, disassembly.text().as_bytes(), force)?;
        written += 1;
    }
    Ok(written)
}

pub fn shader_code(capture: &Capture, id: ObjectId) -> Option<&[u32]> {
    match capture.objects.get(id).map(|entry| &entry.object) {
        Some(Object::Shader(shader)) => Some(&shader.code),
        _ => None,
    }
}
