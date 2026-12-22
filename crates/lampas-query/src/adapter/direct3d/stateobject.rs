use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_direct3d::windows::root_signature::{RootSignatureDesc, parse_root_signature};
use lampas_model::direct3d as md;
use lampas_shader::dxbc::reflect::{ConstantBuffer, Reflection};
use lampas_shader::dxil::state::{LibraryExport, LibraryRuntime};
use lampas_shader::reflect::ShaderStage;

use super::scope::{local_record_footprint, program_identifier_bytes};
use super::state::D3d12State;
use crate::adapter::Error;
use crate::adapter::debug::DebugSearch;

const MAX_DEPTH: u32 = 16;

#[derive(Clone, Debug)]
pub struct ExportReflection {
    pub name: String,
    pub stage: ShaderStage,
    pub reflection: Reflection,
    pub local_root_arguments_table_index: Option<u32>,
}

impl ExportReflection {
    pub fn constant_buffers(&self) -> &[ConstantBuffer] {
        &self.reflection.constant_buffers
    }
}

#[derive(Clone, Debug, Default)]
pub struct StateGraph {
    pub object_flags: u32,
    pub global_blob: Option<Vec<u8>>,
    pub export_signature: BTreeMap<String, Vec<u8>>,
    pub export_default_signature: Vec<(String, Vec<u8>)>,
    pub export_names: BTreeSet<String>,
    pub hit_groups: BTreeMap<String, Vec<String>>,
    pub exports: BTreeMap<String, ExportReflection>,
    pub work_graphs: BTreeMap<String, Vec<md::WorkGraphNode>>,
}

impl StateGraph {
    pub fn record_shaders(&self, export: &str) -> Vec<String> {
        match self.hit_groups.get(export) {
            Some(members) => members.clone(),
            None => vec![export.to_owned()],
        }
    }
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::UnsupportedQuery(message.into())
}

fn collect(
    capture: &Capture,
    id: ObjectId,
    graph: &mut StateGraph,
    depth: u32,
    chain: &mut BTreeSet<ObjectId>,
    search: &DebugSearch,
) -> Result<BTreeMap<String, ExportReflection>, Error> {
    if depth > MAX_DEPTH {
        return Err(unsupported(
            "Direct3D 12 state object collection nesting is too deep".to_owned(),
        ));
    }
    if !chain.insert(id) {
        return Ok(BTreeMap::new());
    }
    let Some(object) = capture.state_objects.get(&id) else {
        return Err(Error::Direct3D(
            lampas_direct3d::file::Error::MissingStateObject {
                state_object: id.raw(),
            },
        ));
    };
    let mut exports = if let Some(base) = object.base {
        collect(capture, base, graph, depth + 1, chain, search)?
    } else {
        BTreeMap::new()
    };
    let mut subobject_names: BTreeMap<usize, String> = BTreeMap::new();
    for (index, subobject) in object.desc.subobjects.iter().enumerate() {
        let name = match subobject {
            md::StateSubobject::DxilLibrary { .. } => format!("dxilLibrary{index}"),
            md::StateSubobject::GlobalRootSignature { .. }
            | md::StateSubobject::GlobalSerializedRootSignature { .. } => {
                format!("globalRootSignature{index}")
            }
            md::StateSubobject::LocalRootSignature { .. }
            | md::StateSubobject::LocalSerializedRootSignature { .. } => {
                format!("localRootSignature{index}")
            }
            _ => continue,
        };
        subobject_names.insert(index, name);
    }
    let mut pending_associations: Vec<(String, Vec<String>)> = Vec::new();
    let mut named_signatures: Vec<(String, Vec<u8>, bool)> = Vec::new();
    for (index, subobject) in object.desc.subobjects.iter().enumerate() {
        match subobject {
            md::StateSubobject::StateObjectConfig { flags } => {
                graph.object_flags |= *flags;
            }
            md::StateSubobject::DxilLibrary {
                library,
                exports: declared,
            } => {
                if library.is_empty() {
                    continue;
                }
                let Some(runtime) = library_runtime(library, search)? else {
                    continue;
                };
                let selected = library_exports(&runtime, declared)?;
                merge_library_runtime(
                    graph,
                    &runtime,
                    declared,
                    &selected,
                    subobject_names.get(&index),
                );
                if graph.global_blob.is_none()
                    && let Some((_, blob)) = runtime.global_signatures.first()
                {
                    graph.global_blob = Some(blob.clone());
                }
                exports.extend(selected);
            }
            md::StateSubobject::ExistingCollection {
                collection,
                exports: declared,
            } => {
                let Some(collection) = collection else {
                    continue;
                };
                let nested = collect(capture, *collection, graph, depth + 1, chain, search)?;
                if declared.is_empty() {
                    exports.extend(nested);
                } else {
                    for export in declared {
                        let original = export.rename.as_deref().unwrap_or(&export.name);
                        if let Some(entry) = nested.get(original) {
                            let mut renamed = entry.clone();
                            renamed.name = export.name.clone();
                            exports.insert(export.name.clone(), renamed);
                        }
                    }
                }
            }
            md::StateSubobject::GlobalRootSignature { root_signature } => {
                if let Some(root_id) = root_signature
                    && let Some(root) = capture.root_signatures.get(root_id)
                {
                    graph.global_blob = Some(root.blob.clone());
                }
            }
            md::StateSubobject::GlobalSerializedRootSignature { blob } => {
                graph.global_blob = Some(blob.clone());
            }
            md::StateSubobject::LocalRootSignature { root_signature } => {
                if let Some(root_id) = root_signature
                    && let Some(root) = capture.root_signatures.get(root_id)
                    && let Some(name) = subobject_names.get(&index)
                {
                    named_signatures.push((name.clone(), root.blob.clone(), true));
                }
            }
            md::StateSubobject::LocalSerializedRootSignature { blob } => {
                if let Some(name) = subobject_names.get(&index) {
                    named_signatures.push((name.clone(), blob.clone(), true));
                }
            }
            md::StateSubobject::SubobjectToExportsAssociation { subobject, exports } => {
                if let Some(name) = subobject_names.get(&(*subobject as usize)) {
                    pending_associations.push((name.clone(), exports.clone()));
                }
            }
            md::StateSubobject::DxilSubobjectToExportsAssociation {
                subobject_name,
                exports,
            } => {
                pending_associations.push((subobject_name.clone(), exports.clone()));
            }
            md::StateSubobject::HitGroup {
                export_name,
                any_hit,
                closest_hit,
                intersection,
                ..
            } => {
                graph.export_names.insert(export_name.clone());
                let mut members = Vec::new();
                for member in [closest_hit, any_hit, intersection].into_iter().flatten() {
                    graph.export_names.insert(member.clone());
                    members.push(member.clone());
                }
                graph.hit_groups.insert(export_name.clone(), members);
            }
            md::StateSubobject::WorkGraph {
                program_name,
                nodes,
                ..
            } => {
                graph
                    .work_graphs
                    .insert(program_name.clone(), nodes.clone());
            }
            _ => {}
        }
    }
    for (name, blob, _local) in named_signatures {
        if exports_for(&pending_associations, &name).is_empty() {
            graph.export_default_signature.push((name, blob));
        } else {
            for export in exports_for(&pending_associations, &name) {
                graph.export_signature.insert(export, blob.clone());
            }
        }
    }
    chain.remove(&id);
    Ok(exports)
}

fn library_exports(
    runtime: &LibraryRuntime,
    declared: &[md::ShaderExport],
) -> Result<BTreeMap<String, ExportReflection>, Error> {
    let available: BTreeMap<&str, &LibraryExport> = runtime
        .exports
        .iter()
        .map(|export| (export.name.as_str(), export))
        .collect();
    let mut out = BTreeMap::new();
    let mut insert = |name: String, entry: &LibraryExport| {
        out.insert(
            name.clone(),
            ExportReflection {
                name,
                stage: entry.stage,
                reflection: entry.reflection.clone(),
                local_root_arguments_table_index: entry.local_root_arguments_table_index,
            },
        );
    };
    if declared.is_empty() {
        for entry in &runtime.exports {
            insert(entry.name.clone(), entry);
        }
        return Ok(out);
    }
    for export in declared {
        let original = export.rename.as_deref().unwrap_or(&export.name);
        let entry = available.get(original).ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(format!(
                "Direct3D 12 state object DXIL library has no export {original:?}"
            )))
        })?;
        insert(export.name.clone(), entry);
    }
    Ok(out)
}

fn merge_library_runtime(
    graph: &mut StateGraph,
    runtime: &LibraryRuntime,
    declared: &[md::ShaderExport],
    selected: &BTreeMap<String, ExportReflection>,
    _subobject_name: Option<&String>,
) {
    let mut final_names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if declared.is_empty() {
        for entry in &runtime.exports {
            final_names
                .entry(entry.name.clone())
                .or_default()
                .push(entry.name.clone());
        }
    } else {
        for export in declared {
            let original = export.rename.as_deref().unwrap_or(&export.name);
            if selected.contains_key(&export.name) {
                final_names
                    .entry(original.to_owned())
                    .or_default()
                    .push(export.name.clone());
            }
        }
    }
    let selected_names: BTreeSet<String> = final_names.keys().cloned().collect();
    for association in &runtime.associations {
        let Some((_, blob)) = runtime
            .local_signatures
            .iter()
            .chain(runtime.global_signatures.iter())
            .find(|(name, _)| *name == association.subobject)
        else {
            continue;
        };
        let targets: Vec<String> = if association.exports.is_empty() {
            if selected_names.is_empty() {
                runtime
                    .exports
                    .iter()
                    .map(|entry| entry.name.clone())
                    .collect()
            } else {
                selected_names.iter().cloned().collect()
            }
        } else {
            association.exports.clone()
        };
        for target in targets {
            let Some(export_names) = final_names.get(&target) else {
                continue;
            };
            for export in export_names {
                graph
                    .export_signature
                    .entry(export.clone())
                    .or_insert_with(|| blob.clone());
            }
        }
    }
}

fn exports_for(associations: &[(String, Vec<String>)], subobject: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (name, exports) in associations {
        if name == subobject {
            out.extend(exports.iter().cloned());
        }
    }
    out
}

pub fn state_graph(
    capture: &Capture,
    id: ObjectId,
    search: &DebugSearch,
) -> Result<StateGraph, Error> {
    let mut graph = StateGraph::default();
    let mut chain = BTreeSet::new();
    graph.exports = collect(capture, id, &mut graph, 0, &mut chain, search)?;
    Ok(graph)
}

fn library_runtime(code: &[u8], search: &DebugSearch) -> Result<Option<LibraryRuntime>, Error> {
    let reflection = match search.library_reflection(code, ShaderStage::Compute) {
        Ok(Some(reflection)) => reflection,
        Ok(None) => return Ok(None),
        Err(error) => {
            return Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
                format!("Direct3D 12 library reflection failed: {error}"),
            )));
        }
    };
    match lampas_shader::dxil::state::library_runtime(code, reflection) {
        Ok(runtime) => Ok(runtime),
        Err(error) => Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
            format!("Direct3D 12 library reflection failed: {error}"),
        ))),
    }
}

pub fn signature_desc(blob: &[u8]) -> Result<RootSignatureDesc, Error> {
    parse_root_signature(blob).map_err(|message| {
        Error::Direct3D(lampas_direct3d::file::Error::Windows(format!(
            "Direct3D 12 root signature is malformed: {message}"
        )))
    })
}

pub fn program_identifier_state(
    capture: &Capture,
    identifier: &md::ProgramIdentifier,
    fallback: Option<ObjectId>,
) -> Result<(ObjectId, String), Error> {
    let bytes = program_identifier_bytes(identifier);
    capture
        .state_object_identifiers
        .iter()
        .find_map(|((object, kind, name), data)| {
            (*kind == md::IdentifierKind::Program && data.as_slice() == bytes.as_slice())
                .then(|| (*object, name.clone()))
        })
        .or_else(|| fallback.map(|object| (object, String::new())))
        .ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(
                "Direct3D 12 SetProgram used a program identifier that was not recorded by capture"
                    .to_owned(),
            ))
        })
}

pub fn program_name(
    capture: &Capture,
    state_object: ObjectId,
    identifier: &md::ProgramIdentifier,
) -> Result<String, Error> {
    let bytes = program_identifier_bytes(identifier);
    capture
        .state_object_identifiers
        .iter()
        .find_map(|((object, kind, name), data)| {
            (*object == state_object
                && *kind == md::IdentifierKind::Program
                && data.as_slice() == bytes.as_slice())
            .then(|| name.clone())
        })
        .ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(
                "Direct3D 12 SetProgram used a program identifier that was not recorded by capture"
                    .to_owned(),
            ))
        })
}

pub fn generic_program(
    capture: &Capture,
    state_object: ObjectId,
    program_name: &str,
) -> Result<(Vec<String>, Vec<u32>), Error> {
    let mut current = Some(state_object);
    for _ in 0..MAX_DEPTH {
        let Some(id) = current else {
            break;
        };
        let Some(object) = capture.state_objects.get(&id) else {
            break;
        };
        for subobject in &object.desc.subobjects {
            match subobject {
                md::StateSubobject::GenericProgram {
                    program_name: name,
                    exports,
                    subobjects,
                }
                | md::StateSubobject::PartialGraphicsProgram {
                    program_name: name,
                    exports,
                    subobjects,
                    ..
                } if name == program_name => {
                    return Ok((exports.clone(), subobjects.clone()));
                }
                _ => {}
            }
        }
        current = object.base;
    }
    Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
        format!(
            "Direct3D 12 state object {} has no generic program {program_name:?}",
            state_object.raw()
        ),
    )))
}

pub struct WorkGraphInstance {
    pub label: String,
    pub export: ExportReflection,
    pub explicit_index: Option<u32>,
    pub local_signature: Option<RootSignatureDesc>,
    pub local_index: Option<u32>,
    pub local_record: Option<Vec<u8>>,
}

pub struct WorkGraphProgram {
    pub state_object: ObjectId,
    pub program_name: String,
    pub graph: Rc<StateGraph>,
    pub global_desc: Option<RootSignatureDesc>,
    pub uses_graphics_state: bool,
    pub instances: Vec<WorkGraphInstance>,
}

pub type WorkGraphTableLoader<'a> = dyn Fn(
        &std::collections::BTreeSet<ObjectId>,
    ) -> Result<std::collections::BTreeMap<ObjectId, Vec<u8>>, Error>
    + 'a;

pub fn work_graph_program(
    capture: &Capture,
    fallback_state_object: Option<ObjectId>,
    identifier: &md::ProgramIdentifier,
    node_local_root_arguments_table: Option<md::BufferRangeStride>,
    search: &DebugSearch,
    load_table: &WorkGraphTableLoader<'_>,
) -> Result<WorkGraphProgram, Error> {
    let (state_object, captured_name) =
        program_identifier_state(capture, identifier, fallback_state_object)?;
    if !capture.state_objects.contains_key(&state_object) {
        return Err(Error::Direct3D(
            lampas_direct3d::file::Error::MissingStateObject {
                state_object: state_object.raw(),
            },
        ));
    }
    let graph = Rc::new(state_graph(capture, state_object, search)?);
    work_graph_program_with_graph(
        state_object,
        captured_name,
        node_local_root_arguments_table,
        graph,
        load_table,
    )
}

pub(crate) fn work_graph_program_cached(
    capture: &Capture,
    fallback_state_object: Option<ObjectId>,
    identifier: &md::ProgramIdentifier,
    node_local_root_arguments_table: Option<md::BufferRangeStride>,
    cache: &mut super::cache::Cache,
    load_table: &WorkGraphTableLoader<'_>,
) -> Result<WorkGraphProgram, Error> {
    let (state_object, captured_name) =
        program_identifier_state(capture, identifier, fallback_state_object)?;
    if !capture.state_objects.contains_key(&state_object) {
        return Err(Error::Direct3D(
            lampas_direct3d::file::Error::MissingStateObject {
                state_object: state_object.raw(),
            },
        ));
    }
    let graph = cache.state_graph(state_object)?;
    work_graph_program_with_graph(
        state_object,
        captured_name,
        node_local_root_arguments_table,
        graph,
        load_table,
    )
}

fn work_graph_program_with_graph(
    state_object: ObjectId,
    captured_name: String,
    node_local_root_arguments_table: Option<md::BufferRangeStride>,
    graph: Rc<StateGraph>,
    load_table: &WorkGraphTableLoader<'_>,
) -> Result<WorkGraphProgram, Error> {
    let program_name = if !captured_name.is_empty() {
        if !graph.work_graphs.contains_key(&captured_name) {
            return Err(Error::UnsupportedQuery(format!(
                "Direct3D 12 state object {} has no work graph program {captured_name:?}",
                state_object.raw()
            )));
        }
        captured_name
    } else if graph.work_graphs.len() == 1 {
        graph
            .work_graphs
            .keys()
            .next()
            .expect("one work graph program")
            .clone()
    } else {
        return Err(Error::UnsupportedQuery(format!(
            "Direct3D 12 state object {} has no recorded work graph program identifier",
            state_object.raw()
        )));
    };
    let nodes = graph
        .work_graphs
        .get(&program_name)
        .expect("work graph program was just checked");
    let mut instances: Vec<WorkGraphInstance> = Vec::new();
    let mut explicit_exports: BTreeSet<String> = BTreeSet::new();
    for node in nodes {
        let Some(export) = graph.exports.get(&node.shader).cloned() else {
            return Err(Error::UnsupportedQuery(format!(
                "Direct3D 12 work graph {program_name:?} node shader {:?} has no reflection export",
                node.shader
            )));
        };
        explicit_exports.insert(node.shader.clone());
        let explicit_index = match node.overrides.local_root_arguments_table_index {
            Some(index) if index != u32::MAX => Some(index),
            Some(_) => None,
            None => export.local_root_arguments_table_index,
        };
        let label = node
            .overrides
            .new_name
            .as_ref()
            .map(|id| format!("{}[{}]", id.name, id.array_index))
            .unwrap_or_else(|| node.shader.clone());
        instances.push(WorkGraphInstance {
            label,
            export,
            explicit_index,
            local_signature: None,
            local_index: None,
            local_record: None,
        });
    }
    for (name, export) in &graph.exports {
        if export.stage == ShaderStage::Node && !explicit_exports.contains(name) {
            instances.push(WorkGraphInstance {
                label: name.clone(),
                export: export.clone(),
                explicit_index: export.local_root_arguments_table_index,
                local_signature: None,
                local_index: None,
                local_record: None,
            });
        }
    }
    let global_desc = graph
        .global_blob
        .as_deref()
        .map(signature_desc)
        .transpose()?;
    let default_signature = graph
        .export_default_signature
        .first()
        .map(|(_, blob)| blob.as_slice());
    for instance in &mut instances {
        let blob = graph
            .export_signature
            .get(&instance.export.name)
            .map(Vec::as_slice)
            .or(default_signature);
        if let Some(blob) = blob {
            instance.local_signature = Some(signature_desc(blob)?);
        }
    }
    let mut used_indices = BTreeSet::new();
    for instance in &instances {
        if instance.local_signature.is_some()
            && let Some(index) = instance.explicit_index
        {
            used_indices.insert(index);
        }
    }
    let mut next_index = 0u32;
    for instance in &mut instances {
        if instance.local_signature.is_none() {
            continue;
        }
        if let Some(index) = instance.explicit_index {
            instance.local_index = Some(index);
        } else {
            while used_indices.contains(&next_index) {
                next_index = next_index.checked_add(1).ok_or_else(|| {
                    Error::Direct3D(lampas_direct3d::file::Error::Windows(
                        "Direct3D 12 work graph node local root arguments table index overflow"
                            .to_owned(),
                    ))
                })?;
            }
            used_indices.insert(next_index);
            instance.local_index = Some(next_index);
            next_index = next_index.saturating_add(1);
        }
    }
    let mut table_resources = BTreeSet::new();
    if let Some(range) = node_local_root_arguments_table
        && instances
            .iter()
            .any(|instance| instance.local_signature.is_some())
    {
        table_resources.insert(range.address.resource);
    }
    let table_contents = load_table(&table_resources)?;
    for instance in &mut instances {
        let (Some(range), Some(desc), Some(index)) = (
            node_local_root_arguments_table,
            &instance.local_signature,
            instance.local_index,
        ) else {
            continue;
        };
        let footprint = local_record_footprint(desc);
        if range.stride != 0 && range.stride < footprint {
            return Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
                format!(
                    "Direct3D 12 work graph node local root arguments table stride {} is smaller than local root signature footprint {footprint}",
                    range.stride
                ),
            )));
        }
        let offset = range
            .address
            .offset
            .checked_add(u64::from(index).checked_mul(range.stride).ok_or_else(|| {
                Error::Direct3D(lampas_direct3d::file::Error::Windows(
                    "Direct3D 12 work graph node local root arguments row offset overflow"
                        .to_owned(),
                ))
            })?)
            .ok_or_else(|| {
                Error::Direct3D(lampas_direct3d::file::Error::Windows(
                    "Direct3D 12 work graph node local root arguments row offset overflow"
                        .to_owned(),
                ))
            })?;
        let end = offset.checked_add(footprint).ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(
                "Direct3D 12 work graph node local root arguments row size overflow".to_owned(),
            ))
        })?;
        if range.size != 0
            && end
                > range
                    .address
                    .offset
                    .checked_add(range.size)
                    .ok_or_else(|| {
                        Error::Direct3D(lampas_direct3d::file::Error::Windows(
                            "Direct3D 12 work graph node local root arguments table size overflow"
                                .to_owned(),
                        ))
                    })?
        {
            return Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
                format!(
                    "Direct3D 12 work graph node local root arguments table entry {index} lies outside the table"
                ),
            )));
        }
        if let Some(data) = table_contents.get(&range.address.resource) {
            let start = usize::try_from(offset).ok();
            let end = usize::try_from(end).ok();
            if let (Some(start), Some(end)) = (start, end)
                && let Some(bytes) = data.get(start..end)
            {
                instance.local_record = Some(bytes.to_vec());
            }
        }
    }
    Ok(WorkGraphProgram {
        state_object,
        program_name,
        uses_graphics_state: graph.object_flags
            & super::scope::STATE_OBJECT_FLAG_WORK_GRAPHS_USE_GRAPHICS_STATE
            != 0,
        graph,
        global_desc,
        instances,
    })
}

fn state_object_error(message: impl Into<String>) -> Error {
    Error::Direct3D(lampas_direct3d::file::Error::Windows(message.into()))
}

#[derive(Clone)]
pub(crate) struct GenericProgramGraphics {
    pub(crate) state_object: ObjectId,
    pub(crate) program_name: String,
    pub(crate) variant_replay: bool,
    pub(crate) stages: Vec<(ShaderStage, &'static str, Vec<u8>)>,
    pub(crate) export_stages: Vec<(ShaderStage, String, Vec<u8>)>,
    pub(crate) input_layout: Vec<md::InputElement>,
    pub(crate) ib_strip_cut_value: u32,
    pub(crate) primitive_topology: Option<u32>,
    pub(crate) render_targets: Option<(u32, [u32; 8])>,
    pub(crate) depth_stencil_format: Option<u32>,
    pub(crate) sample_desc: Option<(u32, u32)>,
    pub(crate) sample_mask: Option<u32>,
    pub(crate) blend: Option<md::BlendDesc>,
    pub(crate) rasterizer: Option<md::RasterizerDesc>,
    pub(crate) depth_stencil: Option<md::DepthStencilDesc>,
}

impl Default for GenericProgramGraphics {
    fn default() -> Self {
        Self {
            state_object: ObjectId::NONE,
            program_name: String::new(),
            variant_replay: false,
            stages: Vec::new(),
            export_stages: Vec::new(),
            input_layout: Vec::new(),
            ib_strip_cut_value: 0,
            primitive_topology: None,
            render_targets: None,
            depth_stencil_format: None,
            sample_desc: None,
            sample_mask: None,
            blend: None,
            rasterizer: None,
            depth_stencil: None,
        }
    }
}

fn collect_program_graphics(
    capture: &Capture,
    state_object: ObjectId,
    indices: &[u32],
    graphics: &mut GenericProgramGraphics,
    depth: u32,
) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(state_object_error(format!(
            "Direct3D 12 state object {} program {} nests partial programs too deeply",
            state_object.raw(),
            graphics.program_name
        )));
    }
    let object = capture.state_objects.get(&state_object).ok_or_else(|| {
        state_object_error(format!(
            "Direct3D 12 state object {} is missing from the capture",
            state_object.raw()
        ))
    })?;
    for index in indices {
        let subobject = object.desc.subobjects.get(*index as usize).ok_or_else(|| {
            state_object_error(format!(
                "Direct3D 12 state object {} program {} references subobject {} of {}",
                state_object.raw(),
                graphics.program_name,
                index,
                object.desc.subobjects.len()
            ))
        })?;
        match subobject {
            md::StateSubobject::Graphics(graphics_subobject) => match graphics_subobject.as_ref() {
                md::PipelineSubobject::InputLayout(elements) => {
                    graphics.input_layout = elements.clone();
                }
                md::PipelineSubobject::IbStripCutValue(value) => {
                    graphics.ib_strip_cut_value = *value;
                }
                md::PipelineSubobject::PrimitiveTopology(value) => {
                    graphics.primitive_topology = Some(*value);
                }
                md::PipelineSubobject::RenderTargetFormats {
                    num_render_targets,
                    formats,
                } => {
                    graphics.render_targets = Some((*num_render_targets, *formats));
                }
                md::PipelineSubobject::DepthStencilFormat(value) => {
                    graphics.depth_stencil_format = Some(*value);
                }
                md::PipelineSubobject::SampleDesc { count, quality } => {
                    graphics.sample_desc = Some((*count, *quality));
                }
                md::PipelineSubobject::SampleMask(value) => {
                    graphics.sample_mask = Some(*value);
                }
                md::PipelineSubobject::Blend(blend) => {
                    graphics.blend = Some(blend.as_ref().clone());
                }
                md::PipelineSubobject::Rasterizer(rasterizer) => {
                    graphics.rasterizer = Some(*rasterizer);
                }
                md::PipelineSubobject::DepthStencil(state) => {
                    graphics.depth_stencil = Some(*state);
                }
                other => {
                    if let Some((stage, name, _, bytecode)) =
                        super::constants::stage_for_subobject(other)
                    {
                        graphics.stages.push((stage, name, bytecode.to_vec()));
                    }
                }
            },
            md::StateSubobject::PartialGraphicsProgram { subobjects, .. } => {
                collect_program_graphics(capture, state_object, subobjects, graphics, depth + 1)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn collect_dxil_libraries(
    capture: &Capture,
    state_object: ObjectId,
    seen: &mut BTreeSet<ObjectId>,
    libraries: &mut Vec<(Vec<u8>, Vec<md::ShaderExport>)>,
    depth: u32,
) {
    if depth > MAX_DEPTH || !seen.insert(state_object) {
        return;
    }
    let Some(object) = capture.state_objects.get(&state_object) else {
        return;
    };
    if let Some(base) = object.base {
        collect_dxil_libraries(capture, base, seen, libraries, depth + 1);
    }
    for subobject in &object.desc.subobjects {
        match subobject {
            md::StateSubobject::DxilLibrary { library, exports } if !library.is_empty() => {
                libraries.push((library.clone(), exports.clone()));
            }
            md::StateSubobject::ExistingCollection {
                collection: Some(collection),
                ..
            } => collect_dxil_libraries(capture, *collection, seen, libraries, depth + 1),
            _ => {}
        }
    }
}

pub(crate) fn resolve_generic_program(
    capture: &Capture,
    state: &D3d12State,
) -> Result<Option<GenericProgramGraphics>, Error> {
    let mut cache = super::cache::Cache::new(capture);
    Ok(resolve_generic_program_cached(capture, state, &mut cache)?
        .map(|program| (*program).clone()))
}

pub(crate) fn resolve_generic_program_cached(
    capture: &Capture,
    state: &D3d12State,
    cache: &mut super::cache::Cache,
) -> Result<Option<Rc<GenericProgramGraphics>>, Error> {
    let Some(md::SetProgram::GenericPipeline { program_identifier }) = state.program.as_ref()
    else {
        return Ok(None);
    };
    let Ok((state_object, name)) =
        program_identifier_state(capture, program_identifier, state.state_object)
    else {
        return Ok(None);
    };
    if let Some(program) = cache.cached_generic_program(state_object, &name) {
        return Ok(Some(program));
    }
    let (declared, indices) = match generic_program(capture, state_object, &name) {
        Ok(program) => program,
        Err(_) => return Ok(None),
    };
    let mut graphics = GenericProgramGraphics {
        state_object,
        program_name: name.clone(),
        ..GenericProgramGraphics::default()
    };
    graphics.variant_replay = capture
        .state_objects
        .get(&state_object)
        .is_some_and(|object| {
            object.desc.subobjects.iter().any(|subobject| {
                matches!(
                    subobject,
                    md::StateSubobject::GenericProgram { program_name, .. }
                        | md::StateSubobject::PartialGraphicsProgram { program_name, .. }
                        if *program_name == graphics.program_name
                )
            })
        });
    collect_program_graphics(capture, state_object, &indices, &mut graphics, 0)?;
    let mut libraries = Vec::new();
    collect_dxil_libraries(
        capture,
        state_object,
        &mut BTreeSet::new(),
        &mut libraries,
        0,
    );
    for (library, exports) in libraries {
        let Ok(ir) = lampas_direct3d::windows::disassemble_dxil(&library) else {
            continue;
        };
        let Ok(entries) = lampas_shader::dxil::trace::library_exports(&ir) else {
            continue;
        };
        let mut chosen: Vec<(String, lampas_shader::reflect::ShaderStage)> = Vec::new();
        if exports.is_empty() {
            for entry in entries {
                chosen.push((entry.name, entry.stage.shader_stage()));
            }
        } else {
            for export in &exports {
                let original = export.rename.as_deref().unwrap_or(&export.name);
                if let Some(entry) = entries.iter().find(|entry| entry.name == original) {
                    chosen.push((original.to_owned(), entry.stage.shader_stage()));
                }
            }
        }
        for (original, stage) in chosen {
            if !declared.is_empty() && !declared.iter().any(|entry| entry == &original) {
                continue;
            }
            graphics
                .export_stages
                .push((stage, original, library.clone()));
        }
    }
    let graphics = Rc::new(graphics);
    cache.insert_generic_program(state_object, name, Rc::clone(&graphics));
    Ok(Some(graphics))
}
