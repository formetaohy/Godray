use std::fmt::Write as _;

use lampas_query::adapter::ShaderText;
use lampas_query::adapter::format::quote;
use lampas_shader::reflect::ShaderStage;

pub fn view(
    pattern: &str,
    limit: usize,
    stage: Option<ShaderStage>,
    shaders: &[ShaderText],
) -> lampas_query::view::ShaderSearchView {
    let needle = pattern.to_lowercase();
    let mut matches = Vec::new();
    let mut total = 0usize;
    for shader in shaders {
        if stage.is_some_and(|stage| !shader.stages.contains(&stage)) {
            continue;
        }
        for (index, line) in shader.text.lines().enumerate() {
            if !line.to_lowercase().contains(&needle) {
                continue;
            }
            total += 1;
            if matches.len() < limit {
                matches.push(lampas_query::view::ShaderMatchView {
                    shader: shader.label.clone(),
                    stage: shader.stage.clone(),
                    line: index + 1,
                    text: line.trim().to_owned(),
                });
            }
        }
    }
    let shown = matches.len();
    lampas_query::view::ShaderSearchView {
        total,
        shown,
        matches,
    }
}

pub fn json(
    pattern: &str,
    limit: usize,
    stage: Option<ShaderStage>,
    shaders: &[ShaderText],
) -> Result<String, crate::Error> {
    crate::output::json(&view(pattern, limit, stage, shaders))
}

pub fn text(
    pattern: &str,
    limit: usize,
    stage: Option<ShaderStage>,
    shaders: &[ShaderText],
) -> String {
    let view = view(pattern, limit, stage, shaders);
    let mut out = String::new();
    for row in &view.matches {
        let _ = writeln!(
            out,
            "match shader={} stage={} line={} text={}",
            quote(&row.shader),
            quote(&row.stage),
            row.line,
            quote(&row.text)
        );
    }
    if view.shown < view.total {
        let _ = writeln!(out, "matches {} shown={}", view.total, view.shown);
    } else {
        let _ = writeln!(out, "matches {}", view.total);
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
