use std::path::Path;

use godray_shader::ShaderStage;

use crate::Error;
use crate::tool::{Scratch, find_tool};

fn naga_stage(stage: ShaderStage) -> Option<naga::ShaderStage> {
    match stage {
        ShaderStage::Vertex => Some(naga::ShaderStage::Vertex),
        ShaderStage::Fragment => Some(naga::ShaderStage::Fragment),
        ShaderStage::Compute => Some(naga::ShaderStage::Compute),
        _ => None,
    }
}

fn compile_naga(
    source: &str,
    stage: naga::ShaderStage,
    entry_point: &str,
) -> Result<Vec<u32>, Error> {
    let options = naga::front::glsl::Options::from(stage);
    let module = naga::front::glsl::Frontend::default()
        .parse(&options, source)
        .map_err(|errors| Error::Compile(format!("GLSL parse failed: {errors:?}")))?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator
        .subgroup_stages(naga::valid::ShaderStages::all())
        .subgroup_operations(naga::valid::SubgroupOperationSet::all());
    let info = validator
        .validate(&module)
        .map_err(|error| Error::Compile(format!("GLSL validation failed: {error:?}")))?;
    let writer_options = naga::back::spv::Options {
        flags: naga::back::spv::WriterFlags::empty(),
        ..Default::default()
    };
    let words = naga::back::spv::write_vec(&module, &info, &writer_options, None)
        .map_err(|error| Error::Compile(format!("SPIR-V emission failed: {error:?}")))?;
    let _ = entry_point;
    Ok(words)
}

fn glslang_stage(stage: ShaderStage) -> Option<&'static str> {
    Some(match stage {
        ShaderStage::Vertex => "vert",
        ShaderStage::Fragment => "frag",
        ShaderStage::Compute => "comp",
        ShaderStage::Geometry => "geom",
        ShaderStage::TessellationControl => "tesc",
        ShaderStage::TessellationEvaluation => "tese",
        ShaderStage::Mesh => "mesh",
        ShaderStage::Task => "task",
        ShaderStage::RayGeneration => "rgen",
        ShaderStage::Intersection => "rint",
        ShaderStage::AnyHit => "rahit",
        ShaderStage::ClosestHit => "rchit",
        ShaderStage::Miss => "rmiss",
        ShaderStage::Callable => "rcall",
        ShaderStage::Object | ShaderStage::Tile | ShaderStage::Node => return None,
    })
}

fn compile_glslang(
    executable: &Path,
    source: &str,
    source_path: Option<&Path>,
    stage: ShaderStage,
) -> Result<Vec<u32>, Error> {
    let stage_name = glslang_stage(stage).ok_or_else(|| {
        Error::Unsupported(format!(
            "GLSL compilation does not support the {} stage",
            stage.name()
        ))
    })?;
    let scratch = Scratch::new("glslang")?;
    let input = scratch.path().join("shader.glsl");
    let output = scratch.path().join("shader.spv");
    std::fs::write(&input, source.as_bytes())?;
    let mut command = std::process::Command::new(executable);
    command
        .arg("-V")
        .arg("--target-env")
        .arg("vulkan1.2")
        .arg("-S")
        .arg(stage_name)
        .arg("-o")
        .arg(&output);
    if let Some(directory) = source_path.and_then(Path::parent)
        && !directory.as_os_str().is_empty()
    {
        command.arg(format!("-I{}", directory.display()));
    }
    command.arg(&input);
    let result = command
        .output()
        .map_err(|error| Error::Compile(format!("glslangValidator launch failed: {error}")))?;
    if !result.status.success() {
        let detail = format!(
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return Err(Error::Compile(format!(
            "GLSL compilation failed: {}",
            detail.trim()
        )));
    }
    let bytes = std::fs::read(&output)?;
    if bytes.len() < 20 || !bytes.len().is_multiple_of(4) {
        return Err(Error::Compile(format!(
            "glslangValidator produced {} bytes of malformed SPIR-V",
            bytes.len()
        )));
    }
    let magic = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes"));
    if magic != 0x0723_0203 {
        return Err(Error::Compile(
            "glslangValidator produced no SPIR-V module".to_owned(),
        ));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}

pub fn compile(
    source: &str,
    source_path: Option<&Path>,
    stage: ShaderStage,
    entry_point: &str,
) -> Result<Vec<u32>, Error> {
    if entry_point != "main" {
        return Err(Error::Unsupported(format!(
            "GLSL entry point is always main, but the captured shader uses {entry_point:?}; use HLSL for custom entry points"
        )));
    }
    let naga_failure = match naga_stage(stage) {
        Some(naga_stage) => match compile_naga(source, naga_stage, entry_point) {
            Ok(words) => return Ok(words),
            Err(error) => Some(error.to_string()),
        },
        None => None,
    };
    let Some(glslang) = find_tool("glslangValidator") else {
        let locations = crate::tool::searched_tool_locations();
        return Err(match naga_failure {
            Some(message) => Error::CompilerMissing(format!(
                "GLSL {} compilation failed in naga ({message}) and requires glslangValidator; searched {locations}",
                stage.name()
            )),
            None => Error::CompilerMissing(format!(
                "GLSL {} compilation requires glslangValidator; searched {locations}",
                stage.name()
            )),
        });
    };
    compile_glslang(&glslang, source, source_path, stage).map_err(|error| match &naga_failure {
        Some(message) => Error::Compile(format!("{error}; naga reported: {message}")),
        None => error,
    })
}
