use std::collections::HashMap;
use std::rc::Rc;

use lampas_core::ObjectId;
use lampas_metal::file::Capture;
use lampas_shader::access::AccessSet;
use lampas_shader::reflect::ShaderStage;

use crate::view::GeometryStageView;

pub struct Cache<'a> {
    capture: &'a Capture,
    accesses: HashMap<ObjectId, Option<Rc<AccessSet>>>,
    stage_views: HashMap<(ObjectId, ShaderStage), Option<Rc<GeometryStageView>>>,
}

impl<'a> Cache<'a> {
    pub fn new(capture: &'a Capture) -> Self {
        Self {
            capture,
            accesses: HashMap::new(),
            stage_views: HashMap::new(),
        }
    }

    pub(crate) fn access(&mut self, function: ObjectId) -> Option<Rc<AccessSet>> {
        if let Some(entry) = self.accesses.get(&function) {
            return entry.clone();
        }
        let value = (|| {
            let function = self.capture.functions.get(&function)?;
            let library = self.capture.libraries.get(&function.library)?;
            lampas_metal::access::function_access(library, function)
        })()
        .map(Rc::new);
        self.accesses.insert(function, value.clone());
        value
    }

    pub(crate) fn stage_view(
        &mut self,
        function_id: ObjectId,
        stage: ShaderStage,
    ) -> Option<Rc<GeometryStageView>> {
        let key = (function_id, stage);
        if let Some(entry) = self.stage_views.get(&key) {
            return entry.clone();
        }
        let view = (|| {
            let function = self.capture.functions.get(&function_id)?;
            let library = self.capture.libraries.get(&function.library)?;
            let io = if library.source {
                let source = std::str::from_utf8(&library.data).ok()?;
                let options = lampas_metal::msl_compile_options(library);
                lampas_shader::stageio::msl(source, &function.name, &options)
                    .ok()
                    .flatten()?
            } else {
                lampas_shader::stageio::metallib(&library.data, &function.name)
                    .ok()
                    .flatten()?
            };
            Some(Rc::new(GeometryStageView::of(
                stage,
                Some(function.name.clone()),
                io,
            )))
        })();
        self.stage_views.insert(key, view.clone());
        view
    }
}
