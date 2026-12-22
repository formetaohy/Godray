use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use lampas_core::ObjectId;
use lampas_direct3d::file::{Capture, Error as FileError};
use lampas_direct3d::windows::root_signature::{RootSignatureDesc, parse_root_signature};
use lampas_shader::access::AccessSet;
use lampas_shader::dxbc::reflect::Reflection;
use lampas_shader::dxil::heap::HeapBindingInfo;
use lampas_shader::reflect::ShaderStage;

use crate::adapter::Error;
use crate::adapter::debug::DebugSearch;
use crate::view::GeometryStageView;

use super::stateobject::{GenericProgramGraphics, StateGraph, state_graph};

type BytecodeKey = (usize, usize);
type ShaderKey = (usize, usize, ShaderStage);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StageSource {
    Pipeline(ObjectId),
    GenericProgram {
        state_object: ObjectId,
        program_name: String,
    },
}

pub struct Cache<'a> {
    capture: &'a Capture,
    search: DebugSearch<'a>,
    reflections: HashMap<ShaderKey, Result<Option<Rc<Reflection>>, String>>,
    accesses: HashMap<BytecodeKey, Option<Rc<AccessSet>>>,
    heap_bindings: HashMap<BytecodeKey, Rc<Vec<HeapBindingInfo>>>,
    root_signatures: HashMap<BytecodeKey, Result<Rc<RootSignatureDesc>, String>>,
    state_graphs: HashMap<ObjectId, Rc<StateGraph>>,
    generic_programs: HashMap<(ObjectId, String), Rc<GenericProgramGraphics>>,
    stage_views: HashMap<StageSource, Rc<Vec<GeometryStageView>>>,
}

fn bytecode_key(bytecode: &[u8]) -> BytecodeKey {
    (bytecode.as_ptr() as usize, bytecode.len())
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
            heap_bindings: HashMap::new(),
            root_signatures: HashMap::new(),
            state_graphs: HashMap::new(),
            generic_programs: HashMap::new(),
            stage_views: HashMap::new(),
        }
    }

    pub(crate) fn reflection(
        &mut self,
        bytecode: &[u8],
        stage: ShaderStage,
    ) -> Result<Option<Rc<Reflection>>, String> {
        let key = (bytecode_key(bytecode).0, bytecode_key(bytecode).1, stage);
        if let Some(entry) = self.reflections.get(&key) {
            return entry.clone();
        }
        let value = super::reflect_bytecode(bytecode, stage, &self.search);
        let value = value.map(|reflection| reflection.map(Rc::new));
        self.reflections.insert(key, value.clone());
        value
    }

    pub(crate) fn access(&mut self, bytecode: &[u8]) -> Option<Rc<AccessSet>> {
        let key = bytecode_key(bytecode);
        if let Some(entry) = self.accesses.get(&key) {
            return entry.clone();
        }
        let value = super::super::shader_access::direct3d(bytecode).map(Rc::new);
        self.accesses.insert(key, value.clone());
        value
    }

    pub(crate) fn heap_bindings(&mut self, bytecode: &[u8]) -> Rc<Vec<HeapBindingInfo>> {
        let key = bytecode_key(bytecode);
        if let Some(entry) = self.heap_bindings.get(&key) {
            return Rc::clone(entry);
        }
        let value = Rc::new(lampas_direct3d::windows::dxil_heap_bindings(bytecode));
        self.heap_bindings.insert(key, Rc::clone(&value));
        value
    }

    pub(crate) fn root_signature(&mut self, blob: &[u8]) -> Option<Rc<RootSignatureDesc>> {
        self.signature_result(blob).ok()
    }

    fn signature_result(&mut self, blob: &[u8]) -> Result<Rc<RootSignatureDesc>, String> {
        let key = bytecode_key(blob);
        if let Some(entry) = self.root_signatures.get(&key) {
            return entry.clone();
        }
        let value = parse_root_signature(blob).map(Rc::new);
        self.root_signatures.insert(key, value.clone());
        value
    }

    pub(crate) fn signature_desc(&mut self, blob: &[u8]) -> Result<Rc<RootSignatureDesc>, Error> {
        self.signature_result(blob).map_err(|message| {
            Error::Direct3D(FileError::Windows(format!(
                "Direct3D 12 root signature is malformed: {message}"
            )))
        })
    }

    pub(crate) fn state_graph(&mut self, state_object: ObjectId) -> Result<Rc<StateGraph>, Error> {
        if let Some(entry) = self.state_graphs.get(&state_object) {
            return Ok(Rc::clone(entry));
        }
        let graph = state_graph(self.capture, state_object, &self.search)?;
        let graph = Rc::new(graph);
        self.state_graphs.insert(state_object, Rc::clone(&graph));
        Ok(graph)
    }

    pub(crate) fn cached_generic_program(
        &self,
        state_object: ObjectId,
        program_name: &str,
    ) -> Option<Rc<GenericProgramGraphics>> {
        self.generic_programs
            .get(&(state_object, program_name.to_owned()))
            .cloned()
    }

    pub(crate) fn insert_generic_program(
        &mut self,
        state_object: ObjectId,
        program_name: String,
        program: Rc<GenericProgramGraphics>,
    ) {
        self.generic_programs
            .insert((state_object, program_name), program);
    }

    pub(crate) fn stage_views(&self, source: &StageSource) -> Option<Rc<Vec<GeometryStageView>>> {
        self.stage_views.get(source).cloned()
    }

    pub(crate) fn insert_stage_views(
        &mut self,
        source: StageSource,
        views: Rc<Vec<GeometryStageView>>,
    ) {
        self.stage_views.insert(source, views);
    }
}
