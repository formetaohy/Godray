use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_direct3d::windows::root_signature::{RootSignatureDesc, parse_root_signature};
use lampas_model::direct3d as md;
use lampas_shader::dxil::state::{LibraryExport, LibraryRuntime};
use lampas_shader::reflect::ShaderStage;

use crate::adapter::Error;
use crate::adapter::debug::DebugSearch;

const MAX_DEPTH: u32 = 16;

#[derive(Clone, Debug)]
pub struct ExportReflection {
    pub name: String,
    pub stage: ShaderStage,
    pub constant_buffers: Vec<lampas_shader::dxbc::reflect::ConstantBuffer>,
    pub local_root_arguments_table_index: Option<u32>,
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
                constant_buffers: entry.constant_buffers.clone(),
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
