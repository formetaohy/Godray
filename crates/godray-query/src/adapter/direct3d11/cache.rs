use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use godray_core::ObjectId;
use godray_direct3d::d3d11::Capture;
use godray_shader::access::AccessSet;
use godray_shader::dxbc::reflect::Reflection;
use godray_shader::reflect::ShaderStage;

use crate::adapter::debug::DebugSearch;
use crate::view::GeometryStageView;

type ReflectionEntry = Result<Option<Rc<Reflection>>, String>;

pub struct Cache<'a> {
    capture: &'a Capture,
    search: DebugSearch<'a>,
    reflections: HashMap<(ObjectId, ShaderStage), ReflectionEntry>,
    accesses: HashMap<ObjectId, Option<Rc<AccessSet>>>,
    stage_views: HashMap<(ObjectId, ShaderStage), Option<Rc<GeometryStageView>>>,
}

impl<'a> Cache<'a> {
    pub fn new(capture: &'a Capture) -> Self {
        Self::with_roots(capture, &[])
    }

    pub fn with_roots(capture: &'a Capture, roots: &[PathBuf]) -> Self {
        Self {
            capture,
            search: DebugSearch::new(&capture.path, &capture.debug_files, roots),
            reflections: HashMap::new(),
            accesses: HashMap::new(),
            stage_views: HashMap::new(),
        }
    }

    pub(crate) fn reflection(
        &mut self,
        shader: ObjectId,
        stage: ShaderStage,
    ) -> Result<Option<Rc<Reflection>>, String> {
        let key = (shader, stage);
        if let Some(entry) = self.reflections.get(&key) {
            return entry.clone();
        }
        let Some(entry) = self.capture.shaders.get(&shader) else {
            self.reflections.insert(key, Ok(None));
            return Ok(None);
        };
        let value = self
            .search
            .reflect(&entry.bytecode, stage)
            .map(|reflection| reflection.map(Rc::new));
        self.reflections.insert(key, value.clone());
        value
    }

    pub(crate) fn access(&mut self, shader: ObjectId) -> Option<Rc<AccessSet>> {
        if let Some(entry) = self.accesses.get(&shader) {
            return entry.clone();
        }
        let value = self
            .capture
            .shaders
            .get(&shader)
            .and_then(|shader| super::super::shader_access::direct3d(&shader.bytecode))
            .map(Rc::new);
        self.accesses.insert(shader, value.clone());
        value
    }

    pub(crate) fn stage_view(
        &mut self,
        shader: ObjectId,
        stage: ShaderStage,
    ) -> Option<Rc<GeometryStageView>> {
        let key = (shader, stage);
        if let Some(entry) = self.stage_views.get(&key) {
            return entry.clone();
        }
        let view = self.capture.shaders.get(&shader).map(|shader| {
            let io = godray_shader::stageio::shader_io(&shader.bytecode, stage).unwrap_or_default();
            Rc::new(GeometryStageView::of(stage, None, io))
        });
        self.stage_views.insert(key, view.clone());
        view
    }
}
