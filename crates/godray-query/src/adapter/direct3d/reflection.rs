use godray_direct3d::file::Capture;
use godray_shader::BindingKind;
use godray_shader::dxbc::reflect::Reflection;
use godray_shader::dxil::reflect::stage_for_kind as function_stage;
use godray_shader::reflect::ShaderStage;

use crate::adapter::debug::DebugSearch;
use crate::reflection::{
    BindingReflection, EntryReflection, HeapBindingReflection, ShaderReflection, TypeReflection,
};

fn reflect_bytecode(
    bytecode: &[u8],
    stage: ShaderStage,
    search: &DebugSearch,
) -> Result<Option<Reflection>, String> {
    super::reflect_bytecode(bytecode, stage, search)
}

fn bindings_from_reflection(reflection: &Reflection) -> Vec<BindingReflection> {
    let mut bindings = Vec::new();
    let mut used_buffers = std::collections::BTreeSet::new();
    for binding in &reflection.bindings {
        let buffer = if binding.kind == BindingKind::UniformBuffer {
            reflection
                .constant_buffers
                .iter()
                .find(|buffer| buffer.space == binding.space && buffer.register == binding.register)
        } else {
            None
        };
        if let Some(buffer) = buffer {
            used_buffers.insert((buffer.space, buffer.register));
        }
        let layout = binding
            .layout
            .clone()
            .or_else(|| buffer.map(|buffer| buffer.layout.clone()));
        bindings.push(BindingReflection {
            kind: binding.kind.name().to_owned(),
            set: binding.space,
            binding: binding.register,
            array: if binding.count <= 1 {
                "scalar".to_owned()
            } else {
                binding.count.to_string()
            },
            name: binding.name.clone(),
            size: layout.as_ref().map(godray_shader::LayoutType::size),
            layout,
        });
    }
    for buffer in &reflection.constant_buffers {
        if used_buffers.contains(&(buffer.space, buffer.register)) {
            continue;
        }
        bindings.push(BindingReflection {
            kind: "uniform buffer".to_owned(),
            set: buffer.space,
            binding: buffer.register,
            array: if buffer.count <= 1 {
                "scalar".to_owned()
            } else {
                buffer.count.to_string()
            },
            name: buffer.name.clone(),
            size: Some(buffer.layout.size()),
            layout: Some(buffer.layout.clone()),
        });
    }
    bindings.sort_by(|left, right| {
        (left.set, left.binding, &left.name).cmp(&(right.set, right.binding, &right.name))
    });
    bindings
}

fn linalg_type(matrix: godray_shader::dxil::linalg::MatrixType) -> TypeReflection {
    TypeReflection {
        kind: "linearAlgebraMatrix".to_owned(),
        component: matrix.component_name().to_owned(),
        component_bits: matrix.component_bits().unwrap_or(0),
        packed: matrix.packed_component(),
        components: None,
        rows: Some(matrix.rows),
        columns: Some(matrix.columns),
        shape: None,
        scope: Some(matrix.scope_name().to_owned()),
        usage: Some(matrix.usage_name().to_owned()),
        bytes: matrix.byte_size(),
        dynamic: false,
        id_count: false,
    }
}

fn convert(
    label: String,
    stage: ShaderStage,
    bytecode: &[u8],
    result: Result<Option<Reflection>, String>,
) -> ShaderReflection {
    let stage_name = stage.name();
    match result {
        Ok(Some(reflection)) => {
            let bindings = bindings_from_reflection(&reflection);
            let types = reflection
                .linalg_matrices
                .iter()
                .copied()
                .map(linalg_type)
                .collect();
            let io = godray_shader::stageio::shader_io(bytecode, stage).unwrap_or_default();
            let (io_inputs, io_outputs) = crate::reflection::stage_io_columns(&io);
            let entries = if reflection.entries.is_empty() {
                vec![EntryReflection {
                    stage: stage_name.to_owned(),
                    name: "-".to_owned(),
                    workgroup: None,
                    group_shared_limit: None,
                    group_shared_bytes: None,
                    inputs: io_inputs,
                    outputs: io_outputs,
                }]
            } else {
                reflection
                    .entries
                    .iter()
                    .map(|entry| {
                        let entry_name = (!entry.name.is_empty()).then_some(entry.name.as_str());
                        let io =
                            godray_shader::stageio::shader_io_entry(bytecode, stage, entry_name)
                                .unwrap_or_default();
                        let (inputs, outputs) = crate::reflection::stage_io_columns(&io);
                        EntryReflection {
                            stage: stage_name.to_owned(),
                            name: entry.name.clone(),
                            workgroup: entry.num_threads,
                            group_shared_limit: entry.group_shared_limit,
                            group_shared_bytes: entry.group_shared_bytes,
                            inputs,
                            outputs,
                        }
                    })
                    .collect()
            };
            ShaderReflection {
                label,
                stage: Some(stage_name.to_owned()),
                shader_model: reflection
                    .shader_model
                    .map(|(major, minor)| format!("{major}.{minor}")),
                entries,
                bindings,
                heap_bindings: Vec::new(),
                push_constants: Vec::new(),
                types,
                features: reflection.features,
                constant_data: Vec::new(),
                issue: None,
            }
        }
        Ok(None) => ShaderReflection {
            label,
            stage: Some(stage_name.to_owned()),
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: Some("shader carries no reflection chunk or metadata".to_owned()),
        },
        Err(error) => ShaderReflection {
            label,
            stage: Some(stage_name.to_owned()),
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: Some(error),
        },
    }
}

fn heap_bindings(bytecode: &[u8]) -> Vec<HeapBindingReflection> {
    godray_direct3d::windows::dxil_heap_bindings(bytecode)
        .into_iter()
        .map(|binding| HeapBindingReflection {
            heap: binding.heap.name().to_owned(),
            kind: binding.kind.name().to_owned(),
            name: binding.name,
            size: binding.size,
            index: binding.index,
            dynamic: binding.index.is_none(),
            layout: binding.layout,
        })
        .collect()
}

fn reflect_module(module: &super::shader::ShaderModule, search: &DebugSearch) -> ShaderReflection {
    let mut shader = match module.stage.shader_stage() {
        Some(stage) => convert(
            module.label.clone(),
            stage,
            module.bytes,
            reflect_bytecode(module.bytes, stage, search),
        ),
        None => library_shader_reflection(module.label.clone(), module.bytes, search),
    };
    shader.heap_bindings = heap_bindings(module.bytes);
    shader
}

pub fn reflection(capture: &Capture, pdb_dirs: &[std::path::PathBuf]) -> Vec<ShaderReflection> {
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    super::shader::modules(capture)
        .iter()
        .map(|module| reflect_module(module, &search))
        .collect()
}

fn library_shader_reflection(
    label: String,
    library_bytes: &[u8],
    search: &DebugSearch,
) -> ShaderReflection {
    if library_bytes.is_empty() {
        return ShaderReflection {
            label,
            stage: Some("library".to_owned()),
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: Some("DXIL library is empty".to_owned()),
        };
    }
    let result = search.library_reflection(library_bytes, ShaderStage::Compute);
    match result {
        Ok(Some(library)) => {
            let entries = library
                .functions
                .iter()
                .filter(|function| function.shader_kind < 16)
                .map(|function| {
                    let stage = function_stage_name(function.shader_kind);
                    let shader_stage = function_stage(function.shader_kind);
                    let workgroup = match &function.extension {
                        Some(godray_shader::dxil::rdat::StageExtension::Node(node)) => {
                            Some(node.num_threads())
                        }
                        Some(godray_shader::dxil::rdat::StageExtension::Compute(info)) => {
                            Some(info.num_threads)
                        }
                        Some(godray_shader::dxil::rdat::StageExtension::Mesh(info)) => {
                            Some(info.num_threads)
                        }
                        Some(godray_shader::dxil::rdat::StageExtension::Amplification(info)) => {
                            Some(info.num_threads)
                        }
                        _ => None,
                    };
                    let name = if function.unmangled_name.is_empty() {
                        function.name.clone()
                    } else {
                        function.unmangled_name.clone()
                    };
                    let group_shared_bytes = match &function.extension {
                        Some(godray_shader::dxil::rdat::StageExtension::Node(info)) => {
                            Some(info.group_shared_bytes)
                        }
                        Some(godray_shader::dxil::rdat::StageExtension::Compute(info)) => {
                            Some(info.group_shared_bytes)
                        }
                        Some(godray_shader::dxil::rdat::StageExtension::Mesh(info)) => {
                            Some(info.group_shared_bytes)
                        }
                        Some(godray_shader::dxil::rdat::StageExtension::Amplification(info)) => {
                            Some(info.group_shared_bytes)
                        }
                        _ => None,
                    };
                    let group_shared_limit = library
                        .reflection
                        .entries
                        .iter()
                        .find(|entry| entry.name == name || entry.name == function.name)
                        .and_then(|entry| entry.group_shared_limit);
                    let (inputs, outputs) = match shader_stage {
                        Some(stage) => {
                            let mut io = godray_shader::stageio::shader_io_entry(
                                library_bytes,
                                stage,
                                Some(function.name.as_str()),
                            )
                            .unwrap_or_default();
                            if io.inputs.is_empty() && io.outputs.is_empty() {
                                io = godray_shader::stageio::shader_io_entry(
                                    library_bytes,
                                    stage,
                                    Some(name.as_str()),
                                )
                                .unwrap_or_default();
                            }
                            crate::reflection::stage_io_columns(&io)
                        }
                        None => (Vec::new(), Vec::new()),
                    };
                    EntryReflection {
                        stage: stage.to_owned(),
                        name,
                        workgroup,
                        group_shared_limit,
                        group_shared_bytes,
                        inputs,
                        outputs,
                    }
                })
                .collect();
            let bindings = bindings_from_reflection(&library.reflection);
            let types = library
                .reflection
                .linalg_matrices
                .iter()
                .copied()
                .map(linalg_type)
                .collect();
            ShaderReflection {
                label,
                stage: Some("library".to_owned()),
                shader_model: library
                    .reflection
                    .shader_model
                    .map(|(major, minor)| format!("{major}.{minor}")),
                entries,
                bindings,
                heap_bindings: Vec::new(),
                push_constants: Vec::new(),
                types,
                features: library.reflection.features.clone(),
                constant_data: Vec::new(),
                issue: None,
            }
        }
        Ok(None) => ShaderReflection {
            label,
            stage: Some("library".to_owned()),
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: Some("DXIL library carries no runtime data chunk".to_owned()),
        },
        Err(error) => ShaderReflection {
            label,
            stage: Some("library".to_owned()),
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: Some(error),
        },
    }
}

fn function_stage_name(kind: u32) -> &'static str {
    match kind {
        0 => "pixel",
        1 => "vertex",
        2 => "geometry",
        3 => "hull",
        4 => "domain",
        5 => "compute",
        6 => "library",
        7 => "ray generation",
        8 => "intersection",
        9 => "any hit",
        10 => "closest hit",
        11 => "miss",
        12 => "callable",
        13 => "mesh",
        14 => "amplification",
        15 => "node",
        _ => "unknown",
    }
}

pub fn reflection_text(
    capture: &Capture,
    filter: Option<&str>,
    pdb_dirs: &[std::path::PathBuf],
    limit: Option<usize>,
) -> Result<String, crate::listing::UnknownKind> {
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    let modules = super::shader::modules(capture);
    let selected: Vec<&super::shader::ShaderModule> = match filter {
        Some(filter) => {
            let selected: Vec<&super::shader::ShaderModule> = modules
                .iter()
                .filter(|module| module.matches_filter(filter))
                .collect();
            if selected.is_empty() {
                return Err(crate::listing::UnknownKind::new(
                    "shader",
                    filter,
                    modules.iter().map(|module| module.label.clone()),
                ));
            }
            selected
        }
        None => modules.iter().collect(),
    };
    let shaders: Vec<ShaderReflection> = selected
        .into_iter()
        .map(|module| reflect_module(module, &search))
        .collect();
    Ok(crate::reflection::reflection_text(&shaders, limit))
}
