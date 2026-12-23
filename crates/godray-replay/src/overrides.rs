use std::collections::BTreeMap;

use ash::vk;
use godray_core::ObjectId;
use godray_frame::Capture;
use godray_model::vulkan::{
    Completeness, Content, ContentLayer, ContentSnapshot, ContentStage, Object,
    SHADER_CODE_TYPE_SPIRV,
};

use crate::error::{Error, check};
use crate::object::Scene;

#[derive(Clone, Debug, Default)]
pub struct Overrides {
    shaders: BTreeMap<ObjectId, Vec<u32>>,
    shader_labels: BTreeMap<ObjectId, String>,
    contents: BTreeMap<ObjectId, Vec<u8>>,
    edits: BTreeMap<(u32, ObjectId), Vec<u8>>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        self.shaders.is_empty() && self.contents.is_empty() && self.edits.is_empty()
    }

    pub fn insert_shader(&mut self, id: ObjectId, words: Vec<u32>) -> Result<(), Error> {
        self.insert_shader_module(id, words, None)
    }

    pub fn insert_compiled_shader(
        &mut self,
        id: ObjectId,
        words: Vec<u32>,
        language: &str,
        entry_point: &str,
    ) -> Result<(), Error> {
        self.insert_shader_module(
            id,
            words,
            Some(format!("source={language} entry={entry_point}")),
        )
    }

    fn insert_shader_module(
        &mut self,
        id: ObjectId,
        words: Vec<u32>,
        label: Option<String>,
    ) -> Result<(), Error> {
        if self.shaders.contains_key(&id) {
            return Err(Error::InvalidOverride(format!(
                "shader {} is replaced more than once",
                id.raw()
            )));
        }
        if let Err(error) = godray_shader::rewrite::load_compatible_module(&words) {
            return Err(Error::InvalidOverride(format!(
                "shader {} replacement is not valid SPIR-V: {error}",
                id.raw()
            )));
        }
        if let Some(label) = label {
            self.shader_labels.insert(id, label);
        }
        self.shaders.insert(id, words);
        Ok(())
    }

    pub fn insert_content(&mut self, id: ObjectId, bytes: Vec<u8>) -> Result<(), Error> {
        if self.contents.contains_key(&id) {
            return Err(Error::InvalidOverride(format!(
                "resource {} content is replaced more than once",
                id.raw()
            )));
        }
        self.contents.insert(id, bytes);
        Ok(())
    }

    pub fn insert_edit(&mut self, event: u32, id: ObjectId, bytes: Vec<u8>) -> Result<(), Error> {
        if self.edits.contains_key(&(event, id)) {
            return Err(Error::InvalidOverride(format!(
                "resource {} content is replaced more than once at event {event}",
                id.raw()
            )));
        }
        self.edits.insert((event, id), bytes);
        Ok(())
    }

    pub fn shaders(&self) -> impl Iterator<Item = (ObjectId, &[u32])> {
        self.shaders
            .iter()
            .map(|(id, words)| (*id, words.as_slice()))
    }

    pub fn contents(&self) -> impl Iterator<Item = (ObjectId, &[u8])> {
        self.contents
            .iter()
            .map(|(id, bytes)| (*id, bytes.as_slice()))
    }

    pub fn edits(&self) -> impl Iterator<Item = (u32, ObjectId, &[u8])> {
        self.edits
            .iter()
            .map(|((event, id), bytes)| (*event, *id, bytes.as_slice()))
    }

    pub fn summary(&self) -> Vec<String> {
        self.shaders
            .iter()
            .map(|(id, words)| match self.shader_labels.get(id) {
                Some(label) => format!("shader {} {label} words={}", id.raw(), words.len()),
                None => format!("shader {} words={}", id.raw(), words.len()),
            })
            .chain(
                self.contents
                    .iter()
                    .map(|(id, bytes)| format!("content {} bytes={}", id.raw(), bytes.len())),
            )
            .chain(self.edits.iter().map(|((event, id), bytes)| {
                format!(
                    "edit event {event} resource {} bytes={}",
                    id.raw(),
                    bytes.len()
                )
            }))
            .collect()
    }
}

pub(crate) fn apply_scene(
    scene: &mut Scene,
    federation: &crate::federation::Federation,
    capture: &Capture,
    frame: u32,
    overrides: &Overrides,
) -> Result<(), Error> {
    for (id, words) in overrides.shaders() {
        let entry = capture
            .objects
            .get(id)
            .ok_or(Error::MissingObject(id.raw()))?;
        let context = federation.object_realm(capture, id)?;
        match &entry.object {
            Object::Shader(_) => {
                if let Some(handle) = scene.shaders.remove(&id) {
                    unsafe { context.device.destroy_shader_module(handle, None) };
                }
                let subject = format!("shader #{}", id.raw());
                let lowered = crate::lower::lower_words(context, words, &subject)?;
                let code = lowered.as_deref().unwrap_or(words);
                let info = vk::ShaderModuleCreateInfo::default().code(code);
                let handle = check("vkCreateShaderModule", unsafe {
                    context.device.create_shader_module(&info, None)
                })?;
                scene.shaders.insert(id, handle);
            }
            Object::ShaderObject(shader) => {
                let replacement = shader_object_replacement(id, shader, words)?;
                let mut patches = std::collections::BTreeMap::new();
                patches.insert(id, replacement);
                scene.replace_shader_object_group(context, capture, &patches)?;
            }
            _ => {
                return Err(Error::InvalidOverride(format!(
                    "object {} is not a shader module or shader object",
                    id.raw()
                )));
            }
        }
    }
    for (id, bytes) in overrides.contents() {
        let entry = capture
            .objects
            .get(id)
            .ok_or(Error::MissingObject(id.raw()))?;
        let base = capture
            .resource_content(frame, id)
            .and_then(|content| content.at(ContentStage::Start));
        let snapshot = override_content(id, &entry.object, base, bytes.to_vec())?;
        scene.start_contents.insert(id, snapshot);
    }
    Ok(())
}

fn shader_object_replacement(
    id: ObjectId,
    shader: &godray_model::vulkan::ShaderObject,
    words: &[u32],
) -> Result<godray_model::vulkan::ShaderObject, Error> {
    if shader.code_type != SHADER_CODE_TYPE_SPIRV {
        return Err(Error::InvalidOverride(format!(
            "shader object {} uses code type {}, which is not SPIR-V and cannot be replaced with SPIR-V",
            id.raw(),
            shader.code_type
        )));
    }
    let mut replacement = shader.clone();
    replacement.code = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    Ok(replacement)
}

pub(crate) fn override_content(
    id: ObjectId,
    resource: &Object,
    base: Option<&ContentSnapshot>,
    bytes: Vec<u8>,
) -> Result<ContentSnapshot, Error> {
    let layouts = base
        .map(|snapshot| snapshot.layouts.clone())
        .unwrap_or_default();
    let content = match resource {
        Object::Buffer(buffer) => {
            if bytes.len() as u64 != buffer.size {
                return Err(Error::InvalidOverride(format!(
                    "buffer {} replacement carries {} bytes, but the buffer holds {} bytes",
                    id.raw(),
                    bytes.len(),
                    buffer.size
                )));
            }
            Content::Buffer {
                buffer: id,
                data: bytes,
            }
        }
        Object::Image(_) => {
            let Some(base) = base else {
                return Err(Error::InvalidOverride(format!(
                    "image {} has no captured content shape to replace",
                    id.raw()
                )));
            };
            let Content::Image {
                image,
                format,
                extent,
                source_samples,
                samples,
                layers,
            } = &base.content
            else {
                return Err(Error::InvalidOverride(format!(
                    "image {} captured content is not image data",
                    id.raw()
                )));
            };
            let expected: usize = layers.iter().map(|layer| layer.data.len()).sum();
            if bytes.len() != expected {
                return Err(Error::InvalidOverride(format!(
                    "image {} replacement carries {} bytes, but the captured image content holds {expected} bytes",
                    id.raw(),
                    bytes.len()
                )));
            }
            let mut cursor = 0usize;
            let mut replaced = Vec::with_capacity(layers.len());
            for layer in layers {
                let end = cursor + layer.data.len();
                replaced.push(ContentLayer {
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    sample: layer.sample,
                    aspect: layer.aspect,
                    row_pitch: layer.row_pitch,
                    data: bytes[cursor..end].to_vec(),
                });
                cursor = end;
            }
            Content::Image {
                image: *image,
                format: *format,
                extent: *extent,
                source_samples: *source_samples,
                samples: *samples,
                layers: replaced,
            }
        }
        _ => {
            return Err(Error::InvalidOverride(format!(
                "object {} is not a buffer or image",
                id.raw()
            )));
        }
    };
    Ok(ContentSnapshot {
        stage: ContentStage::Start,
        layouts,
        content,
        completeness: Completeness::complete(),
    })
}
