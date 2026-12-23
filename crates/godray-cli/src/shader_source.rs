use std::path::PathBuf;

use godray_compile::{
    Artifact, CompileRequest, Contract, Language, MetalOptions, Target, compile, dxbc_contract,
    dxbc_profile, dxil_library_contract, dxil_library_profile, dxil_profile, metallib_contract,
    msl_contract, require_library_same, require_same, spirv_contract,
};
use godray_core::ObjectId;
use godray_model::metal as mm;
use godray_model::vulkan::{Object, SHADER_CODE_TYPE_SPIRV};
use godray_shader::ShaderStage;

use crate::Error;

#[derive(Clone, Debug)]
pub(crate) struct ShaderSourceSpec {
    pub(crate) target: String,
    pub(crate) entry: Option<String>,
    pub(crate) path: PathBuf,
}

impl ShaderSourceSpec {
    pub(crate) fn target_spec(&self) -> String {
        match &self.entry {
            Some(entry) => format!("{}@{entry}", self.target),
            None => self.target.clone(),
        }
    }
}

pub(crate) fn parse_spec(option: &str, spec: &str) -> Result<ShaderSourceSpec, String> {
    let (target, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("{option} expects TARGET[@ENTRY]=FILE, got {spec:?}"))?;
    let (target, entry) = match target.split_once('@') {
        Some((target, entry)) => {
            if entry.is_empty() {
                return Err(format!(
                    "{option} target {target:?} has an empty entry point"
                ));
            }
            (target, Some(entry.to_owned()))
        }
        None => (target, None),
    };
    if target.is_empty() {
        return Err(format!("{option} override has no target before '='"));
    }
    if path.is_empty() {
        return Err(format!("{option} override for {target} has no file path"));
    }
    Ok(ShaderSourceSpec {
        target: target.to_owned(),
        entry,
        path: PathBuf::from(path),
    })
}

fn source_error(target: &str, message: impl Into<String>) -> Error {
    Error::ShaderSource {
        target: target.to_owned(),
        message: message.into(),
    }
}

fn language_description(allowed: &[Language]) -> String {
    let extensions = allowed
        .iter()
        .map(|language| match language {
            Language::Glsl => "GLSL (.glsl/.vert/.frag/.comp)",
            Language::Hlsl => "HLSL (.hlsl)",
            Language::Msl => "Metal MSL (.metal/.msl)",
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("expected {extensions} source")
}

fn read_source(
    spec: &ShaderSourceSpec,
    allowed: &[Language],
    accepted: &str,
) -> Result<(Language, String), Error> {
    let language = Language::from_path(&spec.path).ok_or_else(|| {
        source_error(
            &spec.target,
            format!(
                "{}: cannot infer shader source language; {accepted}",
                spec.path.display()
            ),
        )
    })?;
    if !allowed.contains(&language) {
        return Err(source_error(
            &spec.target,
            format!(
                "{}: {} source is not accepted here; {accepted}",
                spec.path.display(),
                language.name().to_ascii_uppercase()
            ),
        ));
    }
    let source = std::fs::read_to_string(&spec.path)?;
    Ok((language, source))
}

fn parse_source_spec(option: &str, spec: &str) -> Result<ShaderSourceSpec, Error> {
    parse_spec(option, spec).map_err(|message| source_error(spec, message))
}

struct VulkanUsage {
    owner: String,
    stage: ShaderStage,
    name: String,
}

fn vulkan_module_entries(capture: &godray_frame::Capture, module: ObjectId) -> Vec<VulkanUsage> {
    let mut entries: Vec<VulkanUsage> = Vec::new();
    let mut add = |owner: String, stage_flag: u32, entry_point: &str| {
        let Some(stage) = ShaderStage::from_vulkan_flag(stage_flag) else {
            return;
        };
        if entries
            .iter()
            .any(|entry| entry.stage == stage && entry.name == entry_point)
        {
            return;
        }
        entries.push(VulkanUsage {
            owner,
            stage,
            name: entry_point.to_owned(),
        });
    };
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::GraphicsPipeline(pipeline) => {
                for stage in &pipeline.stages {
                    if stage.module == module {
                        add(
                            format!("pipeline:{}", entry.id.raw()),
                            stage.stage,
                            &stage.entry_point,
                        );
                    }
                }
            }
            Object::ComputePipeline(pipeline) => {
                if pipeline.stage.module == module {
                    add(
                        format!("pipeline:{}", entry.id.raw()),
                        pipeline.stage.stage,
                        &pipeline.stage.entry_point,
                    );
                }
            }
            Object::RayTracingPipeline(pipeline) => {
                for stage in &pipeline.stages {
                    if stage.module == module {
                        add(
                            format!("pipeline:{}", entry.id.raw()),
                            stage.stage,
                            &stage.entry_point,
                        );
                    }
                }
            }
            Object::ExecutionGraphPipeline(pipeline) => {
                for stage in &pipeline.stages {
                    if stage.module == module {
                        add(
                            format!("pipeline:{}", entry.id.raw()),
                            stage.stage,
                            &stage.entry_point,
                        );
                    }
                }
            }
            _ => {}
        }
    }
    entries
}

fn entry_list(entries: &[godray_shader::reflect::EntryPoint]) -> String {
    entries
        .iter()
        .map(|entry| format!("{}:{}", entry.stage.name(), entry.name))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn apply_vulkan_overrides(
    capture: &godray_frame::Capture,
    specs: &[String],
    overrides: &mut godray_replay::Overrides,
) -> Result<(), Error> {
    const OPTION: &str = "--shader-source";
    for text in specs {
        let spec = parse_source_spec(OPTION, text)?;
        let (language, source) = read_source(
            &spec,
            &[Language::Glsl, Language::Hlsl],
            &language_description(&[Language::Glsl, Language::Hlsl]),
        )?;
        let raw_id = spec.target.parse::<u32>().map_err(|_| {
            source_error(
                &spec.target,
                format!(
                    "Vulkan shader source target {:?} is not a shader object id",
                    spec.target
                ),
            )
        })?;
        let id = ObjectId::from_raw(raw_id);
        let entry = capture.objects.get(id).ok_or_else(|| {
            source_error(&spec.target, format!("shader object {raw_id} is missing"))
        })?;
        let (original_words, expected, mut validation_entries) = match &entry.object {
            Object::Shader(shader) => {
                let reflection =
                    godray_shader::Reflection::parse(&shader.code).map_err(|error| {
                        source_error(
                            &spec.target,
                            format!("captured shader {raw_id} reflection failed: {error}"),
                        )
                    })?;
                let usages = vulkan_module_entries(capture, id);
                let expected = if let Some(requested) = spec.entry.as_deref() {
                    let matches: Vec<_> = reflection
                        .entry_points
                        .iter()
                        .filter(|entry| entry.name == requested)
                        .collect();
                    if matches.is_empty() {
                        return Err(source_error(
                            &spec.target,
                            format!(
                                "shader module {raw_id} has no entry point {requested:?}; available: {}",
                                entry_list(&reflection.entry_points)
                            ),
                        ));
                    }
                    if matches.len() == 1 {
                        (matches[0].stage, matches[0].name.clone())
                    } else {
                        let narrowed: Vec<_> = matches
                            .iter()
                            .copied()
                            .filter(|entry| {
                                usages.iter().any(|usage| {
                                    usage.stage == entry.stage && usage.name == entry.name
                                })
                            })
                            .collect();
                        if narrowed.len() == 1 {
                            (narrowed[0].stage, narrowed[0].name.clone())
                        } else {
                            return Err(source_error(
                                &spec.target,
                                format!(
                                    "shader module {raw_id} declares entry point {requested:?} for multiple stages ({}); its source cannot select one",
                                    entry_list(
                                        &matches
                                            .iter()
                                            .map(|entry| (*entry).clone())
                                            .collect::<Vec<_>>()
                                    )
                                ),
                            ));
                        }
                    }
                } else if !usages.is_empty() {
                    let mut unique: Vec<(ShaderStage, String)> = Vec::new();
                    for usage in &usages {
                        if !unique
                            .iter()
                            .any(|(stage, name)| *stage == usage.stage && *name == usage.name)
                        {
                            unique.push((usage.stage, usage.name.clone()));
                        }
                    }
                    if unique.len() == 1 {
                        unique.remove(0)
                    } else {
                        let list = unique
                            .iter()
                            .map(|(stage, name)| format!("{}:{name}", stage.name()))
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(source_error(
                            &spec.target,
                            format!(
                                "shader module {raw_id} is used with multiple entry points ({list}); specify --shader-source ID@ENTRY=FILE"
                            ),
                        ));
                    }
                } else if reflection.entry_points.len() == 1 {
                    let only = &reflection.entry_points[0];
                    (only.stage, only.name.clone())
                } else {
                    return Err(source_error(
                        &spec.target,
                        format!(
                            "shader module {raw_id} declares {} entry points ({}); specify --shader-source ID@ENTRY=FILE",
                            reflection.entry_points.len(),
                            entry_list(&reflection.entry_points)
                        ),
                    ));
                };
                (shader.code.clone(), expected, usages)
            }
            Object::ShaderObject(shader) => {
                if shader.code_type != SHADER_CODE_TYPE_SPIRV {
                    return Err(source_error(
                        &spec.target,
                        format!(
                            "shader object {raw_id} uses code type {}, which is not SPIR-V and cannot be replaced with compiled source",
                            shader.code_type
                        ),
                    ));
                }
                let Some(words) = godray_query::adapter::vulkan::shader_object_words(shader) else {
                    return Err(source_error(
                        &spec.target,
                        format!("shader object {raw_id} carries malformed SPIR-V code"),
                    ));
                };
                let stage = ShaderStage::from_vulkan_flag(shader.stage).ok_or_else(|| {
                    source_error(
                        &spec.target,
                        format!(
                            "shader object {raw_id} uses stage flag {:#x}, which is not a single shader stage",
                            shader.stage
                        ),
                    )
                })?;
                if let Some(requested) = spec.entry.as_deref()
                    && requested != shader.entry_point
                {
                    return Err(source_error(
                        &spec.target,
                        format!(
                            "shader object {raw_id} uses entry point {:?}; source replacement must keep that entry point",
                            shader.entry_point
                        ),
                    ));
                }
                let usage = VulkanUsage {
                    owner: format!("shaderObject:{raw_id}"),
                    stage,
                    name: shader.entry_point.clone(),
                };
                (words, (stage, shader.entry_point.clone()), vec![usage])
            }
            _ => {
                return Err(source_error(
                    &spec.target,
                    format!("object {raw_id} is not a shader module or shader object"),
                ));
            }
        };
        if !validation_entries
            .iter()
            .any(|usage| usage.stage == expected.0 && usage.name == expected.1)
        {
            validation_entries.push(VulkanUsage {
                owner: format!("shader:{raw_id}"),
                stage: expected.0,
                name: expected.1.clone(),
            });
        }
        let artifact = compile(&CompileRequest {
            language,
            source: &source,
            source_path: Some(&spec.path),
            target: Target::SpirV {
                stage: expected.0,
                entry_point: &expected.1,
            },
        })
        .map_err(|error| source_error(&spec.target, error.to_string()))?;
        let Artifact::SpirV(words) = artifact else {
            unreachable!("SPIR-V compilation returns SPIR-V words");
        };
        for usage in &validation_entries {
            let original_contract = spirv_contract(&original_words, usage.stage, &usage.name)
                .map_err(|error| {
                    source_error(
                        &spec.target,
                        format!(
                            "captured {} entry point {}:{}: {error}",
                            usage.owner,
                            usage.stage.name(),
                            usage.name
                        ),
                    )
                })?;
            let replacement_contract =
                spirv_contract(&words, usage.stage, &usage.name).map_err(|error| {
                    source_error(
                        &spec.target,
                        format!(
                            "replacement for {} entry point {}:{}: {error}",
                            usage.owner,
                            usage.stage.name(),
                            usage.name
                        ),
                    )
                })?;
            require_same(&original_contract, &replacement_contract).map_err(|error| {
                source_error(
                    &spec.target,
                    format!(
                        "{} entry point {}:{}: {error}",
                        usage.owner,
                        usage.stage.name(),
                        usage.name
                    ),
                )
            })?;
        }
        overrides.insert_compiled_shader(id, words, language.name(), &expected.1)?;
    }
    Ok(())
}

fn d3d12_stage(stage: godray_direct3d::file::ShaderStage) -> ShaderStage {
    use godray_direct3d::file::ShaderStage as Stage;
    match stage {
        Stage::Vertex => ShaderStage::Vertex,
        Stage::Pixel => ShaderStage::Fragment,
        Stage::Domain => ShaderStage::TessellationEvaluation,
        Stage::Hull => ShaderStage::TessellationControl,
        Stage::Geometry => ShaderStage::Geometry,
        Stage::Compute => ShaderStage::Compute,
        Stage::Amplification => ShaderStage::Task,
        Stage::Mesh => ShaderStage::Mesh,
    }
}

fn d3d11_stage(stage: godray_model::direct3d11::ShaderStage) -> ShaderStage {
    use godray_model::direct3d11::ShaderStage as Stage;
    match stage {
        Stage::Vertex => ShaderStage::Vertex,
        Stage::Pixel => ShaderStage::Fragment,
        Stage::Compute => ShaderStage::Compute,
        Stage::Geometry => ShaderStage::Geometry,
        Stage::Hull => ShaderStage::TessellationControl,
        Stage::Domain => ShaderStage::TessellationEvaluation,
    }
}

fn default_pipeline_entry(
    bytecode: &[u8],
    explicit: Option<&str>,
) -> Result<String, godray_compile::Error> {
    if let Some(entry) = explicit {
        return Ok(entry.to_owned());
    }
    if godray_shader::dxil::is_dxil_container(bytecode)
        && let Some((_, metadata)) = godray_shader::dxil::reflect::dxil_metadata(bytecode)?
    {
        match metadata.entry_points.as_slice() {
            [] => {}
            [only] => return Ok(only.clone()),
            entries => {
                return Err(godray_compile::Error::Contract(format!(
                    "captured DXIL shader declares multiple entry points ({}); specify TARGET@ENTRY=FILE",
                    entries.join(", ")
                )));
            }
        }
    }
    Ok("main".to_owned())
}

pub(crate) fn apply_direct3d_overrides(
    capture: &mut godray_direct3d::file::Capture,
    specs: &[String],
) -> Result<Vec<String>, Error> {
    use godray_direct3d::file::ShaderTarget;
    const OPTION: &str = "--shader-source";
    let mut lines = Vec::new();
    for text in specs {
        let spec = parse_source_spec(OPTION, text)?;
        let (language, source) = read_source(
            &spec,
            &[Language::Hlsl],
            &language_description(&[Language::Hlsl]),
        )?;
        let target: ShaderTarget = spec
            .target
            .parse()
            .map_err(|message: String| source_error(&spec.target, message))?;
        let original = capture
            .shader_bytecode(target)
            .map_err(|error| source_error(&spec.target, error.to_string()))?
            .to_vec();
        match target {
            ShaderTarget::Pipeline { stage, .. } => {
                let stage = d3d12_stage(stage);
                let (profile, is_dxbc) = if godray_shader::dxil::is_dxil_container(&original) {
                    (
                        dxil_profile(&original, stage)
                            .map_err(|error| source_error(&spec.target, error.to_string()))?,
                        false,
                    )
                } else if godray_shader::dxbc::is_container(&original) {
                    (
                        dxbc_profile(&original, stage)
                            .map_err(|error| source_error(&spec.target, error.to_string()))?,
                        true,
                    )
                } else {
                    return Err(source_error(
                        &spec.target,
                        "captured Direct3D 12 shader is neither DXBC nor DXIL".to_owned(),
                    ));
                };
                let entry = default_pipeline_entry(&original, spec.entry.as_deref())
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let artifact = if is_dxbc {
                    compile(&CompileRequest {
                        language,
                        source: &source,
                        source_path: Some(&spec.path),
                        target: Target::Dxbc {
                            profile: &profile,
                            entry_point: &entry,
                        },
                    })
                } else {
                    compile(&CompileRequest {
                        language,
                        source: &source,
                        source_path: Some(&spec.path),
                        target: Target::Dxil {
                            profile: &profile,
                            entry_point: Some(&entry),
                        },
                    })
                }
                .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let Artifact::Bytecode(bytes) = artifact else {
                    unreachable!("Direct3D compilation returns bytecode");
                };
                let original_contract = dxbc_contract(&original, stage)
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let replacement_contract = dxbc_contract(&bytes, stage)
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                if let Some(captured_entry) = &original_contract.entry_point
                    && *captured_entry != entry
                {
                    return Err(source_error(
                        &spec.target,
                        format!("entry point is {entry:?}, captured shader is {captured_entry:?}"),
                    ));
                }
                require_same(&original_contract, &replacement_contract)
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let length = bytes.len();
                capture.override_shader(target, bytes)?;
                lines.push(format!(
                    "override shader-source {target} language=hlsl stage={} entry={entry} bytes={length}\n",
                    stage.name()
                ));
            }
            ShaderTarget::StateLibrary { .. } => {
                if spec.entry.is_some() {
                    return Err(source_error(
                        &spec.target,
                        "a state object DXIL library compiles every export; @ENTRY is not allowed"
                            .to_owned(),
                    ));
                }
                let profile = dxil_library_profile(&original)
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let artifact = compile(&CompileRequest {
                    language,
                    source: &source,
                    source_path: Some(&spec.path),
                    target: Target::Dxil {
                        profile: &profile,
                        entry_point: None,
                    },
                })
                .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let Artifact::Bytecode(bytes) = artifact else {
                    unreachable!("Direct3D compilation returns bytecode");
                };
                let original_contract = dxil_library_contract(&original)
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let replacement_contract = dxil_library_contract(&bytes)
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                require_library_same(&original_contract, &replacement_contract)
                    .map_err(|error| source_error(&spec.target, error.to_string()))?;
                let exports = original_contract.exports.len();
                let length = bytes.len();
                capture.override_shader(target, bytes)?;
                lines.push(format!(
                    "override shader-source {target} language=hlsl profile={profile} exports={exports} bytes={length}\n"
                ));
            }
        }
    }
    Ok(lines)
}

pub(crate) fn apply_direct3d11_overrides(
    capture: &mut godray_direct3d::d3d11::Capture,
    specs: &[String],
) -> Result<Vec<String>, Error> {
    const OPTION: &str = "--shader-source";
    let mut lines = Vec::new();
    for text in specs {
        let spec = parse_source_spec(OPTION, text)?;
        let (language, source) = read_source(
            &spec,
            &[Language::Hlsl],
            &language_description(&[Language::Hlsl]),
        )?;
        let raw_id = spec.target.parse::<u32>().map_err(|_| {
            source_error(
                &spec.target,
                format!(
                    "Direct3D 11 shader source target {:?} is not a shader id",
                    spec.target
                ),
            )
        })?;
        let id = ObjectId::from_raw(raw_id);
        let shader = capture.shaders.get(&id).ok_or_else(|| {
            source_error(
                &spec.target,
                format!("Direct3D 11 shader {raw_id} is missing"),
            )
        })?;
        let original = shader.bytecode.clone();
        let stage = d3d11_stage(shader.stage);
        if !godray_shader::dxbc::is_container(&original)
            || godray_shader::dxil::is_dxil_container(&original)
        {
            return Err(source_error(
                &spec.target,
                format!("Direct3D 11 shader {raw_id} is not a DXBC container"),
            ));
        }
        let profile = dxbc_profile(&original, stage)
            .map_err(|error| source_error(&spec.target, error.to_string()))?;
        let entry = spec.entry.clone().unwrap_or_else(|| "main".to_owned());
        let artifact = compile(&CompileRequest {
            language,
            source: &source,
            source_path: Some(&spec.path),
            target: Target::Dxbc {
                profile: &profile,
                entry_point: &entry,
            },
        })
        .map_err(|error| source_error(&spec.target, error.to_string()))?;
        let Artifact::Bytecode(bytes) = artifact else {
            unreachable!("Direct3D compilation returns bytecode");
        };
        let original_contract = dxbc_contract(&original, stage)
            .map_err(|error| source_error(&spec.target, error.to_string()))?;
        let replacement_contract = dxbc_contract(&bytes, stage)
            .map_err(|error| source_error(&spec.target, error.to_string()))?;
        require_same(&original_contract, &replacement_contract)
            .map_err(|error| source_error(&spec.target, error.to_string()))?;
        let length = bytes.len();
        capture.override_shader(id, bytes)?;
        lines.push(format!(
            "override shader-source {} language=hlsl stage={} entry={entry} bytes={length}\n",
            id.raw(),
            stage.name()
        ));
    }
    Ok(lines)
}

pub(crate) fn apply_metal_overrides(
    capture: &mut godray_metal::file::Capture,
    specs: &[String],
) -> Result<Vec<String>, Error> {
    const OPTION: &str = "--shader-source";
    let mut lines = Vec::new();
    for text in specs {
        let spec = parse_source_spec(OPTION, text)?;
        if spec.entry.is_some() {
            return Err(source_error(
                &spec.target,
                "Metal library source replacement compiles every captured function; @ENTRY is not allowed"
                    .to_owned(),
            ));
        }
        let (_language, source) = read_source(
            &spec,
            &[Language::Msl],
            &language_description(&[Language::Msl]),
        )?;
        let raw_id = spec.target.parse::<u32>().map_err(|_| {
            source_error(
                &spec.target,
                format!(
                    "Metal shader source target {:?} is not a library id",
                    spec.target
                ),
            )
        })?;
        let id = ObjectId::from_raw(raw_id);
        let library = capture.libraries.get(&id).ok_or_else(|| {
            source_error(&spec.target, format!("Metal library {raw_id} is missing"))
        })?;
        let options = MetalOptions {
            language_version: library.compile_options.language_version,
            macros: library.compile_options.macro_definitions(),
        };
        let mut functions: Vec<&mm::Function> = capture
            .functions
            .values()
            .filter(|function| function.library == id)
            .collect();
        functions.sort_by(|left, right| left.name.cmp(&right.name));
        if functions.is_empty() {
            return Err(source_error(
                &spec.target,
                format!("Metal library {raw_id} has no captured functions to validate"),
            ));
        }
        let original_contracts: Vec<Contract> = if library.source {
            if library.data.is_empty() {
                return Err(source_error(
                    &spec.target,
                    format!("Metal library {raw_id} carries no captured shader source"),
                ));
            }
            let original = std::str::from_utf8(&library.data).map_err(|_| {
                source_error(
                    &spec.target,
                    format!("Metal library {raw_id} captured source is not UTF-8"),
                )
            })?;
            functions
                .iter()
                .map(|function| msl_contract(original, &function.name, &options))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| source_error(&spec.target, error.to_string()))?
        } else if !library.data.is_empty() {
            functions
                .iter()
                .map(|function| metallib_contract(&library.data, &function.name))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| source_error(&spec.target, error.to_string()))?
        } else {
            return Err(source_error(
                &spec.target,
                format!(
                    "Metal library {raw_id} carries no captured source or metallib to verify the reflection contract"
                ),
            ));
        };
        let artifact = compile(&CompileRequest {
            language: Language::Msl,
            source: &source,
            source_path: Some(&spec.path),
            target: Target::Metallib { options: &options },
        })
        .map_err(|error| source_error(&spec.target, error.to_string()))?;
        let Artifact::Bytecode(metallib) = artifact else {
            unreachable!("Metal compilation returns bytecode");
        };
        for (function, original_contract) in functions.iter().zip(original_contracts) {
            let replacement_contract =
                metallib_contract(&metallib, &function.name).map_err(|error| {
                    source_error(
                        &spec.target,
                        format!("compiled metal library function {}: {error}", function.name),
                    )
                })?;
            require_same(&original_contract, &replacement_contract).map_err(|error| {
                source_error(&spec.target, format!("function {}: {error}", function.name))
            })?;
        }
        let function_count = functions.len();
        let bytes = metallib.len();
        capture.override_shader_library_metallib(id, metallib)?;
        lines.push(format!(
            "override shader-source library {} language=msl functions={function_count} bytes={bytes}\n",
            id.raw()
        ));
    }
    Ok(lines)
}
