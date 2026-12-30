mod contract;
mod glsl;
mod hlsl;
mod tool;

use std::path::Path;

use godray_shader::ShaderStage;
use thiserror::Error;

pub use contract::{
    BindingContract, Contract, LibraryContract, dxbc_contract, dxbc_profile, dxil_library_contract,
    dxil_library_profile, dxil_profile, require_library_same, require_same, spirv_contract,
};

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    Contract(String),
    #[error("{0}")]
    Compile(String),
    #[error("{0}")]
    CompilerMissing(String),
    #[error("{0}")]
    Shader(#[from] godray_shader::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Glsl,
    Hlsl,
}

impl Language {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Glsl => "glsl",
            Self::Hlsl => "hlsl",
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "glsl" | "vert" | "frag" | "geom" | "tesc" | "tese" | "comp" | "mesh" | "task"
            | "rgen" | "rint" | "rahit" | "rchit" | "rmiss" | "rcall" => Some(Self::Glsl),
            "hlsl" | "hlsli" | "fx" | "fxh" => Some(Self::Hlsl),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Artifact {
    SpirV(Vec<u32>),
    Bytecode(Vec<u8>),
}

#[derive(Clone, Debug)]
pub enum Target<'a> {
    SpirV {
        stage: ShaderStage,
        entry_point: &'a str,
    },
    Dxbc {
        profile: &'a str,
        entry_point: &'a str,
    },
    Dxil {
        profile: &'a str,
        entry_point: Option<&'a str>,
    },
}

#[derive(Clone, Debug)]
pub struct CompileRequest<'a> {
    pub language: Language,
    pub source: &'a str,
    pub source_path: Option<&'a Path>,
    pub target: Target<'a>,
}

pub fn compile(request: &CompileRequest<'_>) -> Result<Artifact, Error> {
    match (&request.language, &request.target) {
        (Language::Glsl, Target::SpirV { stage, entry_point }) => Ok(Artifact::SpirV(
            glsl::compile(request.source, request.source_path, *stage, entry_point)?,
        )),
        (Language::Hlsl, Target::SpirV { stage, entry_point }) => {
            let profile = spirv_profile(*stage);
            Ok(Artifact::SpirV(hlsl::compile_spirv(
                request.source,
                request.source_path,
                profile,
                entry_point,
            )?))
        }
        (
            Language::Hlsl,
            Target::Dxbc {
                profile,
                entry_point,
            },
        ) => Ok(Artifact::Bytecode(hlsl::compile_dxbc(
            request.source,
            request.source_path,
            profile,
            entry_point,
        )?)),
        (
            Language::Hlsl,
            Target::Dxil {
                profile,
                entry_point,
            },
        ) => Ok(Artifact::Bytecode(hlsl::compile_dxil(
            request.source,
            request.source_path,
            profile,
            *entry_point,
        )?)),
        (language, target) => Err(Error::Unsupported(format!(
            "cannot compile {} source into {}",
            language.name(),
            target_name(target)
        ))),
    }
}

pub const fn spirv_profile(stage: ShaderStage) -> &'static str {
    match stage {
        ShaderStage::Vertex => "vs_6_0",
        ShaderStage::TessellationControl => "hs_6_0",
        ShaderStage::TessellationEvaluation => "ds_6_0",
        ShaderStage::Geometry => "gs_6_0",
        ShaderStage::Fragment => "ps_6_0",
        ShaderStage::Compute => "cs_6_0",
        ShaderStage::Task => "as_6_5",
        ShaderStage::Mesh => "ms_6_5",
        ShaderStage::RayGeneration
        | ShaderStage::Intersection
        | ShaderStage::AnyHit
        | ShaderStage::ClosestHit
        | ShaderStage::Miss
        | ShaderStage::Callable => "lib_6_3",
        ShaderStage::Node => {
            panic!("stage has no HLSL shader profile")
        }
    }
}

fn target_name(target: &Target<'_>) -> &'static str {
    match target {
        Target::SpirV { .. } => "SPIR-V",
        Target::Dxbc { .. } => "DXBC",
        Target::Dxil { .. } => "DXIL",
    }
}
