use lampas_direct3d::file::Capture;
use lampas_model::direct3d as md;
use lampas_shader::BindingKind;
use lampas_shader::dxbc::reflect::Reflection;
use lampas_shader::reflect::ShaderStage;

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
            size: layout.as_ref().map(lampas_shader::LayoutType::size),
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

fn linalg_type(matrix: lampas_shader::dxil::linalg::MatrixType) -> TypeReflection {
    TypeReflection {
        kind: "linearAlgebraMatrix".to_owned(),
        component: matrix.component_name().to_owned(),
        component_bits: matrix.component_bits().unwrap_or(0),
        packed: matrix.packed_component(),
        components: None,
        rows: Some(matrix.rows),
        columns: Some(matrix.columns),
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
            let io = lampas_shader::stageio::shader_io(bytecode, stage).unwrap_or_default();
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
                            lampas_shader::stageio::shader_io_entry(bytecode, stage, entry_name)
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
    lampas_direct3d::windows::dxil_heap_bindings(bytecode)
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

fn push_shader(
    shaders: &mut Vec<ShaderReflection>,
    owner: &str,
    stage_name: &str,
    stage: ShaderStage,
    bytecode: &[u8],
    search: &DebugSearch,
) {
    if bytecode.is_empty() {
        return;
    }
    let label = format!("{owner}:{stage_name}");
    let mut shader = convert(
        label,
        stage,
        bytecode,
        reflect_bytecode(bytecode, stage, search),
    );
    shader.heap_bindings = heap_bindings(bytecode);
    shaders.push(shader);
}

pub fn reflection(capture: &Capture, pdb_dirs: &[std::path::PathBuf]) -> Vec<ShaderReflection> {
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    let mut shaders = Vec::new();
    for (id, pipeline) in &capture.pipelines {
        let owner = format!("pipeline:{}", id.raw());
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                push_shader(
                    &mut shaders,
                    &owner,
                    "vs",
                    ShaderStage::Vertex,
                    &graphics.vs,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "hs",
                    ShaderStage::TessellationControl,
                    &graphics.hs,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "ds",
                    ShaderStage::TessellationEvaluation,
                    &graphics.ds,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "gs",
                    ShaderStage::Geometry,
                    &graphics.gs,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "ps",
                    ShaderStage::Fragment,
                    &graphics.ps,
                    &search,
                );
            }
            md::PipelineDesc::Compute(compute) => {
                push_shader(
                    &mut shaders,
                    &owner,
                    "cs",
                    ShaderStage::Compute,
                    &compute.cs,
                    &search,
                );
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::VertexShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "vs",
                                ShaderStage::Vertex,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "ps",
                                ShaderStage::Fragment,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "ds",
                                ShaderStage::TessellationEvaluation,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "hs",
                                ShaderStage::TessellationControl,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "gs",
                                ShaderStage::Geometry,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "cs",
                                ShaderStage::Compute,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "as",
                                ShaderStage::Task,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "ms",
                                ShaderStage::Mesh,
                                bytes,
                                &search,
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    for (id, state_object) in &capture.state_objects {
        let mut index = 0usize;
        for subobject in &state_object.desc.subobjects {
            if let md::StateSubobject::DxilLibrary { library, .. } = subobject {
                let label = format!("state:{}:library:{index}", id.raw());
                let mut shader = library_shader_reflection(label, library, &search);
                shader.heap_bindings = heap_bindings(library);
                shaders.push(shader);
                index += 1;
            }
        }
    }
    shaders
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
                        Some(lampas_shader::dxil::rdat::StageExtension::Node(node)) => {
                            Some(node.num_threads())
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Compute(info)) => {
                            Some(info.num_threads)
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Mesh(info)) => {
                            Some(info.num_threads)
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Amplification(info)) => {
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
                        Some(lampas_shader::dxil::rdat::StageExtension::Node(info)) => {
                            Some(info.group_shared_bytes)
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Compute(info)) => {
                            Some(info.group_shared_bytes)
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Mesh(info)) => {
                            Some(info.group_shared_bytes)
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Amplification(info)) => {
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
                            let mut io = lampas_shader::stageio::shader_io_entry(
                                library_bytes,
                                stage,
                                Some(function.name.as_str()),
                            )
                            .unwrap_or_default();
                            if io.inputs.is_empty() && io.outputs.is_empty() {
                                io = lampas_shader::stageio::shader_io_entry(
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

fn function_stage(kind: u32) -> Option<ShaderStage> {
    Some(match kind {
        0 => ShaderStage::Fragment,
        1 => ShaderStage::Vertex,
        2 => ShaderStage::Geometry,
        3 => ShaderStage::TessellationControl,
        4 => ShaderStage::TessellationEvaluation,
        5 => ShaderStage::Compute,
        7 => ShaderStage::RayGeneration,
        8 => ShaderStage::Intersection,
        9 => ShaderStage::AnyHit,
        10 => ShaderStage::ClosestHit,
        11 => ShaderStage::Miss,
        12 => ShaderStage::Callable,
        13 => ShaderStage::Mesh,
        14 => ShaderStage::Task,
        15 => ShaderStage::Node,
        _ => return None,
    })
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
) -> String {
    let shaders = crate::reflection::filtered(reflection(capture, pdb_dirs), filter);
    crate::reflection::reflection_text(&shaders)
}
