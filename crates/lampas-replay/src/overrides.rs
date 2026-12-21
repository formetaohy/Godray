use std::collections::BTreeMap;

use ash::vk;
use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::vulkan::{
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
        if let Err(error) = lampas_shader::rewrite::load_compatible_module(&words) {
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
    shader: &lampas_model::vulkan::ShaderObject,
    words: &[u32],
) -> Result<lampas_model::vulkan::ShaderObject, Error> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::{Buffer, MemoryBinding};

    fn buffer(size: u64) -> Object {
        Object::Buffer(Buffer {
            size,
            usage: 0,
            usage_flags2: false,
            flags: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            device_address_alignment: None,

            memory: MemoryBinding::default(),

            memory_group: None,
            video_profiles: Vec::new(),
        })
    }

    #[test]
    fn overrides_validate_and_summarize_replacements() {
        let mut overrides = Overrides::default();
        assert!(overrides.is_empty());
        let id = ObjectId::from_raw(5);
        let header = vec![0x0723_0203, 0x0001_0000, 0, 4, 0];
        overrides.insert_shader(id, header.clone()).unwrap();
        assert!(matches!(
            overrides.insert_shader(id, header.clone()),
            Err(Error::InvalidOverride(_))
        ));
        let compiled = ObjectId::from_raw(9);
        overrides
            .insert_compiled_shader(compiled, header.clone(), "glsl", "main")
            .unwrap();
        assert_eq!(
            overrides.summary().first().map(String::as_str),
            Some("shader 5 words=5")
        );
        assert_eq!(
            overrides.summary().get(1).map(String::as_str),
            Some("shader 9 source=glsl entry=main words=5")
        );
        assert!(matches!(
            overrides.insert_shader(ObjectId::from_raw(6), vec![]),
            Err(Error::InvalidOverride(_))
        ));
        overrides
            .insert_content(ObjectId::from_raw(7), vec![1, 2, 3, 4])
            .unwrap();
        assert!(matches!(
            overrides.insert_content(ObjectId::from_raw(7), vec![1]),
            Err(Error::InvalidOverride(_))
        ));
        overrides
            .insert_edit(12, ObjectId::from_raw(8), vec![5, 6])
            .unwrap();
        assert!(matches!(
            overrides.insert_edit(12, ObjectId::from_raw(8), vec![1]),
            Err(Error::InvalidOverride(_))
        ));
        overrides
            .insert_edit(13, ObjectId::from_raw(8), vec![7])
            .unwrap();
        assert_eq!(
            overrides.summary(),
            vec![
                "shader 5 words=5",
                "shader 9 source=glsl entry=main words=5",
                "content 7 bytes=4",
                "edit event 12 resource 8 bytes=2",
                "edit event 13 resource 8 bytes=1",
            ]
        );
        assert!(!overrides.is_empty());
    }

    #[test]
    fn shader_object_replacement_requires_spirv_and_replaces_code_bytes() {
        let id = ObjectId::from_raw(10);
        let mut shader = lampas_model::vulkan::ShaderObject {
            flags: 0,
            stage: 0x10,
            next_stage: 0,
            link_group: 0,
            code_type: SHADER_CODE_TYPE_SPIRV,
            code: vec![],
            entry_point: "main".to_owned(),
            set_layouts: Vec::new(),
            push_constants: Vec::new(),
            custom_resolve: None,
            specialization: lampas_model::vulkan::Specialization {
                constants: Vec::new(),
                data: Vec::new(),
            },
            required_subgroup_size: None,
            mappings: Vec::new(),
        };
        let words = vec![0x0723_0203, 0x0001_0000, 0, 4, 0];
        let replacement = shader_object_replacement(id, &shader, &words).unwrap();
        assert_eq!(
            replacement.code,
            words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<u8>>()
        );
        assert_eq!(replacement.entry_point, "main");
        shader.code_type = lampas_model::vulkan::SHADER_CODE_TYPE_BINARY;
        let error = shader_object_replacement(id, &shader, &words).unwrap_err();
        assert!(error.to_string().contains("not SPIR-V"));
    }

    #[test]
    fn content_override_checks_shape_and_replaces_buffer_bytes() {
        let id = ObjectId::from_raw(8);
        let snapshot = override_content(id, &buffer(4), None, vec![9, 8, 7, 6]).unwrap();
        assert_eq!(snapshot.stage, ContentStage::Start);
        assert!(snapshot.is_complete());
        assert!(matches!(
            snapshot.content,
            Content::Buffer { buffer, data } if buffer == id && data == vec![9, 8, 7, 6]
        ));
        let error = override_content(id, &buffer(4), None, vec![1, 2]).unwrap_err();
        assert!(error.to_string().contains("carries 2 bytes"));
        let error = override_content(
            id,
            &Object::Semaphore(lampas_model::vulkan::Semaphore {
                timeline: false,
                initial_value: 0,
            }),
            None,
            Vec::new(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("not a buffer or image"));
    }

    #[test]
    fn content_override_distributes_image_layers_and_checks_total_size() {
        let id = ObjectId::from_raw(9);
        let layer = |mip_level: u32, array_layer: u32, data: Vec<u8>| ContentLayer {
            mip_level,
            array_layer,
            sample: 0,
            aspect: lampas_image::ImageAspect::Color,
            row_pitch: 8,
            data,
        };
        let snapshot = ContentSnapshot {
            stage: ContentStage::Start,
            layouts: Vec::new(),
            content: Content::Image {
                image: id,
                format: lampas_image::PixelFormat::R8G8B8A8Unorm,
                extent: [2, 2, 1],
                source_samples: 1,
                samples: lampas_model::vulkan::ContentSamples::Single,
                layers: vec![layer(0, 0, vec![1; 16]), layer(1, 0, vec![2; 4])],
            },
            completeness: Completeness::complete(),
        };
        let image = Object::Image(lampas_model::vulkan::Image {
            extent: [2, 2, 1],
            format: 37,
            external_format: None,
            external_properties: None,
            migration_format: None,
            migration_sampled: false,
            mip_levels: 2,
            array_layers: 1,
            samples: 1,
            usage: 0,
            flags: 0,
            tiling: 0,
            image_type: 1,
            sharing_mode: 0,
            queue_families: Vec::new(),
            view_formats: Vec::new(),
            stencil_usage: None,
            external_handle_types: 0,
            downsample_factors: None,
            optical_flow_usage: None,
            tiling_control: None,
            compression: None,
            initial_layout: 0,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        });
        let replacement: Vec<u8> = (0..20).collect();
        let result = override_content(id, &image, Some(&snapshot), replacement).unwrap();
        let Content::Image { layers, .. } = result.content else {
            panic!("expected image content");
        };
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].row_pitch, 8);
        assert_eq!(layers[0].data, (0..16).collect::<Vec<u8>>());
        assert_eq!(layers[1].mip_level, 1);
        assert_eq!(layers[1].data, (16..20).collect::<Vec<u8>>());
        let error = override_content(id, &image, Some(&snapshot), vec![0; 19]).unwrap_err();
        assert!(error.to_string().contains("holds 20 bytes"));
    }
}
