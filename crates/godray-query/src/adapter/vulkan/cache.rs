use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use godray_core::ObjectId;
use godray_model::vulkan::{Object, SHADER_CODE_TYPE_SPIRV};
use godray_shader::access::AccessSet;
use godray_shader::reflect::ShaderStage;
use godray_shader::{Reflection, stageio};
use godray_vulkan::frame::{Capture, Frame, ResolvedBinding};

use crate::view::GeometryStageView;

use super::reflection::{module_access, module_reflection, words_of_object};

#[derive(Default)]
pub struct Cache {
    reflections: BTreeMap<ObjectId, Option<Rc<Reflection>>>,
    accesses: BTreeMap<ObjectId, Option<Rc<AccessSet>>>,
    stage_views: HashMap<(ObjectId, ShaderStage, String), Option<Rc<GeometryStageView>>>,
    descriptors: HashMap<(u32, u32), Rc<Vec<ResolvedBinding>>>,
}

impl Cache {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reflection(
        &mut self,
        capture: &Capture,
        module: ObjectId,
    ) -> Option<Rc<Reflection>> {
        if let Some(entry) = self.reflections.get(&module) {
            return entry.clone();
        }
        let value = module_reflection(capture, module).map(Rc::new);
        self.reflections.insert(module, value.clone());
        value
    }

    pub(crate) fn access(&mut self, capture: &Capture, module: ObjectId) -> Option<Rc<AccessSet>> {
        if let Some(entry) = self.accesses.get(&module) {
            return entry.clone();
        }
        let value = module_access(capture, module).map(Rc::new);
        self.accesses.insert(module, value.clone());
        value
    }

    pub(crate) fn stage_view(
        &mut self,
        capture: &Capture,
        module: ObjectId,
        stage: ShaderStage,
        entry_point: &str,
    ) -> Option<Rc<GeometryStageView>> {
        let key = (module, stage, entry_point.to_owned());
        if let Some(entry) = self.stage_views.get(&key) {
            return entry.clone();
        }
        let io = match capture.objects.get(module).map(|entry| &entry.object) {
            Some(Object::Shader(shader)) if !shader.code.is_empty() => stageio::spirv(
                &shader.code,
                stage,
                (!entry_point.is_empty()).then_some(entry_point),
            )
            .unwrap_or_default(),
            Some(Object::ShaderObject(object))
                if object.code_type == SHADER_CODE_TYPE_SPIRV
                    && !object.code.is_empty()
                    && object.code.len().is_multiple_of(4) =>
            {
                let Some(words) = words_of_object(object) else {
                    self.stage_views.insert(key, None);
                    return None;
                };
                stageio::spirv(
                    &words,
                    stage,
                    (!entry_point.is_empty()).then_some(entry_point),
                )
                .unwrap_or_default()
            }
            _ => {
                self.stage_views.insert(key, None);
                return None;
            }
        };
        let view = Rc::new(GeometryStageView::of(
            stage,
            (!entry_point.is_empty()).then(|| entry_point.to_owned()),
            io,
        ));
        self.stage_views.insert(key, Some(Rc::clone(&view)));
        Some(view)
    }

    pub(crate) fn descriptors(
        &mut self,
        capture: &Capture,
        frame: &Frame,
        event: u32,
    ) -> Option<Rc<Vec<ResolvedBinding>>> {
        let key = (frame.frame, event);
        if let Some(entry) = self.descriptors.get(&key) {
            return Some(Rc::clone(entry));
        }
        let entry = frame.event(event)?;
        let bindings = Rc::new(entry.descriptors(capture));
        self.descriptors.insert(key, Rc::clone(&bindings));
        Some(bindings)
    }
}
