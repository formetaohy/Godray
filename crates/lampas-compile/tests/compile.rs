use lampas_compile::{
    Artifact, CompileRequest, Error, Language, MetalOptions, Target, compile,
    dxil_library_contract, metallib_contract, msl_contract, require_library_same, require_same,
    spirv_contract,
};
#[cfg(windows)]
use lampas_compile::{dxbc_contract, dxbc_profile, dxil_profile};
use lampas_shader::ShaderStage;

const GLSL_VERTEX: &str = r#"#version 450
layout(location = 0) in vec3 position;
layout(location = 0) out vec4 tint;
void main() {
    gl_Position = vec4(position, 1.0);
    tint = vec4(1.0, 0.0, 0.0, 1.0);
}
"#;

const GLSL_UNIFORM: &str = r#"#version 450
layout(set = 0, binding = 0, std140) uniform Params {
    vec4 color;
    float scale;
} params;
layout(location = 0) out vec4 outColor;
void main() {
    outColor = params.color * params.scale;
    gl_Position = vec4(0.0, 0.0, 0.0, 1.0);
}
"#;

fn compile_glsl(source: &str, stage: ShaderStage, entry: &str) -> Vec<u32> {
    match compile(&CompileRequest {
        language: Language::Glsl,
        source,
        source_path: None,
        target: Target::SpirV {
            stage,
            entry_point: entry,
        },
    })
    .expect("GLSL compiles")
    {
        Artifact::SpirV(words) => words,
        other => panic!("expected SPIR-V, got {other:?}"),
    }
}

#[test]
fn glsl_compiles_to_spirv_with_validated_entry_point_and_contract() {
    let words = compile_glsl(GLSL_VERTEX, ShaderStage::Vertex, "main");
    let contract = spirv_contract(&words, ShaderStage::Vertex, "main").unwrap();
    assert_eq!(contract.stage, Some(ShaderStage::Vertex));
    assert_eq!(contract.entry_point.as_deref(), Some("main"));
    assert!(contract.push_constants == Some(0));
    assert!(matches!(
        spirv_contract(&words, ShaderStage::Fragment, "main"),
        Err(Error::Contract(_))
    ));
}

#[test]
fn glsl_reflection_contract_accepts_matching_source_and_rejects_changed_layout() {
    let original = compile_glsl(GLSL_UNIFORM, ShaderStage::Vertex, "main");
    let original_contract = spirv_contract(&original, ShaderStage::Vertex, "main").unwrap();
    assert!(
        original_contract
            .bindings
            .iter()
            .any(|binding| binding.kind == lampas_shader::BindingKind::UniformBuffer)
    );
    let same = compile_glsl(GLSL_UNIFORM, ShaderStage::Vertex, "main");
    let same_contract = spirv_contract(&same, ShaderStage::Vertex, "main").unwrap();
    require_same(&original_contract, &same_contract).unwrap();

    let changed_source = GLSL_UNIFORM.replace("float scale;", "float scale;\n    vec4 extra;");
    let changed = compile_glsl(&changed_source, ShaderStage::Vertex, "main");
    let changed_contract = spirv_contract(&changed, ShaderStage::Vertex, "main").unwrap();
    let error = require_same(&original_contract, &changed_contract).unwrap_err();
    assert!(error.to_string().contains("binding"), "{error}");
}

#[test]
fn glsl_rejects_custom_entry_points_and_unsupported_stages() {
    let error = compile(&CompileRequest {
        language: Language::Glsl,
        source: GLSL_VERTEX,
        source_path: None,
        target: Target::SpirV {
            stage: ShaderStage::Vertex,
            entry_point: "other",
        },
    })
    .unwrap_err();
    assert!(matches!(error, Error::Unsupported(_)));
    let error = compile(&CompileRequest {
        language: Language::Glsl,
        source: GLSL_VERTEX,
        source_path: None,
        target: Target::SpirV {
            stage: ShaderStage::Geometry,
            entry_point: "main",
        },
    })
    .unwrap_err();
    assert!(
        matches!(error, Error::Unsupported(_) | Error::Compile(_)),
        "{error}"
    );
}

#[cfg(windows)]
const HLSL_PIXEL: &str = r#"cbuffer Params : register(b0) {
    float4 color;
};
float4 main() : SV_Target {
    return color;
}
"#;

#[cfg(windows)]
fn compile_hlsl_dxil(source: &str, profile: &str, entry: &str) -> Vec<u8> {
    match compile(&CompileRequest {
        language: Language::Hlsl,
        source,
        source_path: None,
        target: Target::Dxil {
            profile,
            entry_point: Some(entry),
        },
    })
    .expect("HLSL compiles to DXIL")
    {
        Artifact::Bytecode(bytes) => bytes,
        other => panic!("expected bytecode, got {other:?}"),
    }
}

#[cfg(windows)]
fn compile_hlsl_dxbc(source: &str, profile: &str, entry: &str) -> Vec<u8> {
    match compile(&CompileRequest {
        language: Language::Hlsl,
        source,
        source_path: None,
        target: Target::Dxbc {
            profile,
            entry_point: entry,
        },
    })
    .expect("HLSL compiles to DXBC")
    {
        Artifact::Bytecode(bytes) => bytes,
        other => panic!("expected bytecode, got {other:?}"),
    }
}

#[cfg(windows)]
#[test]
fn direct3d_compilers_produce_reflectable_bytecode_and_choose_profiles() {
    let dxil = compile_hlsl_dxil(HLSL_PIXEL, "ps_6_0", "main");
    assert_eq!(
        dxil_profile(&dxil, ShaderStage::Fragment).unwrap(),
        "ps_6_0"
    );
    let contract = dxbc_contract(&dxil, ShaderStage::Fragment).unwrap();
    assert_eq!(contract.stage, Some(ShaderStage::Fragment));
    assert_eq!(contract.entry_point.as_deref(), Some("main"));
    assert!(contract.bindings.iter().any(|binding| binding.kind
        == lampas_shader::BindingKind::UniformBuffer
        && binding.buffer_size == Some(16)));
    assert!(matches!(
        dxbc_contract(&dxil, ShaderStage::Vertex),
        Err(Error::Contract(_))
    ));

    let dxbc = compile_hlsl_dxbc(HLSL_PIXEL, "ps_5_0", "main");
    assert_eq!(
        dxbc_profile(&dxbc, ShaderStage::Fragment).unwrap(),
        "ps_5_0"
    );
    let contract = dxbc_contract(&dxbc, ShaderStage::Fragment).unwrap();
    assert_eq!(contract.stage, Some(ShaderStage::Fragment));
    assert!(contract.bindings.iter().any(|binding| binding.kind
        == lampas_shader::BindingKind::UniformBuffer
        && binding.buffer_size == Some(16)));
}

#[cfg(windows)]
#[test]
fn hlsl_compiles_to_spirv_with_entry_point_contract() {
    let artifact = compile(&CompileRequest {
        language: Language::Hlsl,
        source: "float4 main() : SV_Target { return float4(1.0, 0.0, 0.0, 1.0); }",
        source_path: None,
        target: Target::SpirV {
            stage: ShaderStage::Fragment,
            entry_point: "main",
        },
    })
    .expect("HLSL compiles to SPIR-V");
    let Artifact::SpirV(words) = artifact else {
        panic!("expected SPIR-V");
    };
    let contract = spirv_contract(&words, ShaderStage::Fragment, "main").unwrap();
    assert_eq!(contract.stage, Some(ShaderStage::Fragment));
    assert_eq!(contract.entry_point.as_deref(), Some("main"));
    assert!(contract.bindings.is_empty());
}

#[cfg(windows)]
#[test]
fn direct3d_contract_rejects_changed_cbuffer_and_reports_compile_errors() {
    let original = compile_hlsl_dxbc(HLSL_PIXEL, "ps_5_0", "main");
    let original_contract = dxbc_contract(&original, ShaderStage::Fragment).unwrap();
    let changed_source = HLSL_PIXEL.replace("float4 color;", "float4 color;\n    float4 extra;");
    let changed = compile_hlsl_dxbc(&changed_source, "ps_5_0", "main");
    let changed_contract = dxbc_contract(&changed, ShaderStage::Fragment).unwrap();
    let error = require_same(&original_contract, &changed_contract).unwrap_err();
    assert!(error.to_string().contains("binding"), "{error}");

    let error = compile(&CompileRequest {
        language: Language::Hlsl,
        source: "float4 main() : SV_Target { return undefined_identifier; }",
        source_path: None,
        target: Target::Dxil {
            profile: "ps_6_0",
            entry_point: Some("main"),
        },
    })
    .unwrap_err();
    assert!(matches!(error, Error::Compile(_)), "{error}");
}

#[test]
fn metal_source_contract_matches_reflection_and_reports_unknown_function() {
    let source = r#"#include <metal_stdlib>
using namespace metal;
struct Params { float4 color; };
fragment float4 fragment_main(constant Params& params [[buffer(0)]]) {
    return params.color;
}
"#;
    let options = MetalOptions {
        language_version: Some((2 << 16) | 4),
        macros: Vec::new(),
    };
    assert_eq!(options.metal_version(), Some((2, 4)));
    let contract = msl_contract(source, "fragment_main", &options).unwrap();
    assert_eq!(contract.stage, Some(ShaderStage::Fragment));
    assert_eq!(contract.entry_point.as_deref(), Some("fragment_main"));
    assert!(contract.bindings.iter().any(|binding| binding.kind
        == lampas_shader::BindingKind::UniformBuffer
        && binding.binding == 0));
    let error = msl_contract(source, "missing", &options).unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
    let result = compile(&CompileRequest {
        language: Language::Msl,
        source,
        source_path: None,
        target: Target::Metallib { options: &options },
    });
    #[cfg(not(target_os = "macos"))]
    assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
    #[cfg(target_os = "macos")]
    if let Ok(Artifact::Bytecode(bytes)) = result {
        assert!(bytes.starts_with(b"MTLB"));
    }
}

#[cfg(windows)]
#[test]
fn hlsl_source_includes_relative_files() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-compile-include-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let header = directory.join("params.hlsl");
    std::fs::write(
        &header,
        "float4 tint() { return float4(0.25, 0.5, 0.75, 1.0); }\n",
    )
    .unwrap();
    let source_path = directory.join("shader.hlsl");
    let source = "#include \"params.hlsl\"\nfloat4 main() : SV_Target { return tint(); }\n";
    std::fs::write(&source_path, source).unwrap();
    let artifact = compile(&CompileRequest {
        language: Language::Hlsl,
        source,
        source_path: Some(&source_path),
        target: Target::Dxil {
            profile: "ps_6_0",
            entry_point: Some("main"),
        },
    });
    let _ = std::fs::remove_dir_all(&directory);
    assert!(artifact.is_ok(), "{artifact:?}");
}

#[cfg(windows)]
#[test]
fn dxil_library_sources_compile_and_preserve_export_contract() {
    let source = r#"cbuffer Params : register(b0) { float4 color; };
[shader("pixel")]
float4 ps_main() : SV_Target {
    return color;
}
"#;
    let artifact = compile(&CompileRequest {
        language: Language::Hlsl,
        source,
        source_path: None,
        target: Target::Dxil {
            profile: "lib_6_3",
            entry_point: None,
        },
    })
    .expect("HLSL library compiles");
    let Artifact::Bytecode(bytes) = artifact else {
        panic!("expected bytecode");
    };
    let contract = dxil_library_contract(&bytes).expect("library reflection");
    let export = contract
        .exports
        .get("ps_main")
        .unwrap_or_else(|| panic!("library exports: {:?}", contract.exports.keys()));
    assert_eq!(export.stage, Some(ShaderStage::Fragment));
    assert_eq!(export.entry_point.as_deref(), Some("ps_main"));
    assert!(
        export.bindings.iter().any(|binding| {
            binding.kind == lampas_shader::BindingKind::UniformBuffer
                && binding.buffer_size == Some(16)
        }),
        "{export:?}"
    );
}

#[test]
fn dxil_library_contract_rejects_omitted_exports() {
    let original = lampas_compile::LibraryContract {
        exports: std::collections::BTreeMap::from([(
            "main".to_owned(),
            lampas_compile::Contract {
                stage: Some(ShaderStage::Fragment),
                entry_point: Some("main".to_owned()),
                bindings: Vec::new(),
                push_constants: None,
            },
        )]),
    };
    let empty = lampas_compile::LibraryContract {
        exports: std::collections::BTreeMap::new(),
    };
    let error = require_library_same(&original, &empty).unwrap_err();
    assert!(
        error.to_string().contains("omits captured export main"),
        "{error}"
    );
    let _ = (
        dxil_library_contract,
        metallib_contract,
        require_library_same,
    );
}
