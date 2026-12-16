use std::fmt::Write as _;

use lampas_query::adapter::ShaderText;
use lampas_query::adapter::format::quote;
use lampas_shader::reflect::ShaderStage;

pub fn text(
    pattern: &str,
    limit: usize,
    stage: Option<ShaderStage>,
    shaders: &[ShaderText],
) -> String {
    let needle = pattern.to_lowercase();
    let mut out = String::new();
    let mut total = 0usize;
    let mut shown = 0usize;
    for shader in shaders {
        if stage.is_some_and(|stage| !shader.stages.contains(&stage)) {
            continue;
        }
        for (index, line) in shader.text.lines().enumerate() {
            if !line.to_lowercase().contains(&needle) {
                continue;
            }
            total += 1;
            if shown < limit {
                let _ = writeln!(
                    out,
                    "match shader={} stage={} line={} text={}",
                    quote(&shader.label),
                    quote(&shader.stage),
                    index + 1,
                    quote(line.trim())
                );
                shown += 1;
            }
        }
    }
    if shown < total {
        let _ = writeln!(out, "matches {total} shown={shown}");
    } else {
        let _ = writeln!(out, "matches {total}");
    }
    out
}

pub fn trace_stage(stage: crate::ShaderTraceArg) -> ShaderStage {
    match stage {
        crate::ShaderTraceArg::Vertex => ShaderStage::Vertex,
        crate::ShaderTraceArg::TessellationControl => ShaderStage::TessellationControl,
        crate::ShaderTraceArg::TessellationEvaluation => ShaderStage::TessellationEvaluation,
        crate::ShaderTraceArg::Geometry => ShaderStage::Geometry,
        crate::ShaderTraceArg::Fragment => ShaderStage::Fragment,
        crate::ShaderTraceArg::Compute => ShaderStage::Compute,
        crate::ShaderTraceArg::Task => ShaderStage::Task,
        crate::ShaderTraceArg::Mesh => ShaderStage::Mesh,
        crate::ShaderTraceArg::Object => ShaderStage::Object,
        crate::ShaderTraceArg::Tile => ShaderStage::Tile,
        crate::ShaderTraceArg::RayGeneration => ShaderStage::RayGeneration,
        crate::ShaderTraceArg::Intersection => ShaderStage::Intersection,
        crate::ShaderTraceArg::AnyHit => ShaderStage::AnyHit,
        crate::ShaderTraceArg::ClosestHit => ShaderStage::ClosestHit,
        crate::ShaderTraceArg::Miss => ShaderStage::Miss,
        crate::ShaderTraceArg::Callable => ShaderStage::Callable,
    }
}
