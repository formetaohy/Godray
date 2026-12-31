use std::collections::BTreeSet;

use crate::{AuditSeverity, BindingReport, DrawReport};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineIssue {
    pub event: u32,
    pub code: &'static str,
    pub message: String,
    pub severity: AuditSeverity,
}

impl PipelineIssue {
    pub fn new(event: u32, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            event,
            code,
            message: message.into(),
            severity: AuditSeverity::Warning,
        }
    }

    pub fn with_severity(mut self, severity: AuditSeverity) -> Self {
        self.severity = severity;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderInput {
    pub key: String,
    pub name: String,
}

impl ShaderInput {
    pub fn new(key: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VertexAttribute {
    pub key: String,
    pub binding: u32,
    pub offset: u64,
    pub format_bytes: Option<u64>,
}

impl VertexAttribute {
    pub fn new(
        key: impl Into<String>,
        binding: u32,
        offset: u64,
        format_bytes: Option<u64>,
    ) -> Self {
        Self {
            key: key.into(),
            binding,
            offset,
            format_bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexBuffer {
    pub binding: u32,
    pub stride: u64,
}

impl VertexBuffer {
    pub const fn new(binding: u32, stride: u64) -> Self {
        Self { binding, stride }
    }
}

fn binding_name(binding: &BindingReport) -> String {
    if binding.name.is_empty() {
        String::new()
    } else {
        format!(" \"{}\"", binding.name)
    }
}

fn missing_detail(detail: &str) -> bool {
    detail
        .split_whitespace()
        .any(|word| matches!(word, "unbound" | "missing" | "empty"))
}

pub fn unbound_binding_issues(event: u32, report: &DrawReport) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    let mut reported = BTreeSet::new();
    for binding in &report.bindings {
        if binding.resource.is_some()
            || binding.stage.is_empty()
            || binding.kind == "class-instance"
            || matches!(
                binding.stage,
                "ray generation" | "closest hit" | "any hit" | "miss" | "intersection" | "callable"
            )
        {
            continue;
        }
        if binding
            .access
            .is_some_and(|access| !access.reads() && !access.writes())
        {
            continue;
        }
        let Some(detail) = binding.detail.as_deref() else {
            continue;
        };
        if !missing_detail(detail) {
            continue;
        }
        let key = (
            binding.stage,
            binding.kind,
            binding.set,
            binding.binding,
            binding.name.clone(),
        );
        if !reported.insert(key) {
            continue;
        }
        issues.push(PipelineIssue::new(
            event,
            "unbound-shader-binding",
            format!(
                "{} stage {}{} at set {} binding {} is not bound",
                binding.stage,
                binding.kind,
                binding_name(binding),
                binding.set,
                binding.binding
            ),
        ));
    }
    issues
}

pub fn vertex_input_issues(
    event: u32,
    shader_inputs: &[ShaderInput],
    attributes: &[VertexAttribute],
    buffers: &[VertexBuffer],
    unbound_severity: AuditSeverity,
) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    let mut unbound = BTreeSet::new();
    for input in shader_inputs {
        let Some(attribute) = attributes
            .iter()
            .find(|attribute| attribute.key.eq_ignore_ascii_case(&input.key))
        else {
            issues.push(PipelineIssue::new(
                event,
                "missing-vertex-attribute",
                format!(
                    "vertex shader input {} ({}) has no pipeline vertex attribute",
                    input.key, input.name
                ),
            ));
            continue;
        };
        let Some(buffer) = buffers
            .iter()
            .find(|buffer| buffer.binding == attribute.binding)
        else {
            if unbound.insert(attribute.binding) {
                issues.push(
                    PipelineIssue::new(
                        event,
                        "unbound-vertex-buffer",
                        format!(
                            "vertex input binding {} used by {} ({}) has no bound vertex buffer",
                            attribute.binding, input.key, input.name
                        ),
                    )
                    .with_severity(unbound_severity),
                );
            }
            continue;
        };
        if buffer.stride > 0
            && let Some(bytes) = attribute.format_bytes
            && attribute.offset.saturating_add(bytes) > buffer.stride
        {
            issues.push(
                PipelineIssue::new(
                    event,
                    "vertex-stride-too-small",
                    format!(
                        "vertex input binding {} has stride {} but {} ({}) reads {} bytes at offset {}",
                        attribute.binding,
                        buffer.stride,
                        input.key,
                        input.name,
                        bytes,
                        attribute.offset
                    ),
                )
                .with_severity(AuditSeverity::Error),
            );
        }
    }
    issues
}

pub fn draw_state_issues(event: u32, report: &DrawReport) -> Vec<PipelineIssue> {
    draw_state_issues_with_depth_rule(event, report, true)
}

pub fn draw_state_issues_with_depth_rule(
    event: u32,
    report: &DrawReport,
    depth_requires_attachment: bool,
) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    if depth_requires_attachment
        && let Some(depth) = &report.depth_stencil
        && report.depth.is_none()
        && !report.render_targets.is_empty()
    {
        let mut enabled = Vec::new();
        if depth.depth_test {
            enabled.push("depth test");
        }
        if depth.depth_write {
            enabled.push("depth write");
        }
        if depth.stencil_test {
            enabled.push("stencil test");
        }
        if !enabled.is_empty() {
            issues.push(PipelineIssue::new(
                event,
                "depth-without-attachment",
                format!(
                    "{} enabled without a depth or stencil attachment",
                    enabled.join(" and ")
                ),
            ));
        }
    }
    if let Some((index, viewport)) =
        report
            .viewport_rects
            .iter()
            .enumerate()
            .find(|(_, viewport)| {
                !viewport.width.is_finite()
                    || !viewport.height.is_finite()
                    || viewport.width == 0.0
                    || viewport.height == 0.0
            })
    {
        issues.push(PipelineIssue::new(
            event,
            "empty-viewport",
            format!(
                "viewport {index} has size {}x{}",
                viewport.width, viewport.height
            ),
        ));
    }
    let scissor_enabled = report
        .rasterizer
        .as_ref()
        .and_then(|rasterizer| rasterizer.scissor)
        .unwrap_or(true);
    if scissor_enabled
        && let Some((index, rect)) = report
            .scissor_rects
            .iter()
            .enumerate()
            .find(|(_, rect)| rect.right <= rect.left || rect.bottom <= rect.top)
    {
        issues.push(PipelineIssue::new(
            event,
            "empty-scissor",
            format!(
                "scissor {index} is {}x{} at {},{}",
                rect.right.saturating_sub(rect.left),
                rect.bottom.saturating_sub(rect.top),
                rect.left,
                rect.top
            ),
        ));
    }
    issues
}

pub fn dedupe_pipeline_issues(issues: Vec<PipelineIssue>) -> Vec<PipelineIssue> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for issue in issues {
        let key = (issue.code, issue.message.clone());
        if seen.insert(key) {
            result.push(issue);
        }
    }
    result
}

pub(crate) fn semantic_shader_inputs(
    inputs: &[crate::view::GeometryStageColumnView],
) -> Vec<ShaderInput> {
    inputs
        .iter()
        .filter(|column| column.builtin.is_none() && column.used)
        .filter_map(|column| {
            let semantic = column.semantic.as_deref()?;
            Some(ShaderInput::new(semantic, column.name.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BindingAccess, DepthStencilStateReport, RasterizerStateReport, ScissorStateReport,
        StencilFaceReport, ViewportStateReport,
    };

    fn face() -> StencilFaceReport {
        StencilFaceReport {
            fail: "KEEP".to_owned(),
            pass: "KEEP".to_owned(),
            zfail: "KEEP".to_owned(),
            compare: "ALWAYS".to_owned(),
        }
    }

    #[test]
    fn draw_state_issues_report_missing_attachments_and_empty_regions() {
        let mut report = DrawReport::new(0, 7, "draw".to_owned());
        report.depth_stencil = Some(DepthStencilStateReport {
            depth_test: true,
            depth_write: false,
            depth_compare: "LESS".to_owned(),
            depth_bounds_test: None,
            stencil_test: true,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front: face(),
            back: face(),
        });
        assert!(
            draw_state_issues(7, &report)
                .iter()
                .all(|issue| issue.code != "depth-without-attachment"),
            "draws without color targets must not report depth state"
        );
        report.render_targets.push(crate::AttachmentReport {
            label: "color".to_owned(),
            resource: None,
        });
        report.viewport_rects.push(ViewportStateReport {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 64.0,
            min_depth: 0.0,
            max_depth: 1.0,
        });
        report.scissor_rects.push(ScissorStateReport {
            left: 4,
            top: 8,
            right: 4,
            bottom: 16,
        });
        report.rasterizer = Some(RasterizerStateReport {
            fill: "SOLID".to_owned(),
            cull: "NONE".to_owned(),
            front_ccw: false,
            depth_bias: 0.0,
            depth_bias_clamp: None,
            slope_scaled_depth_bias: None,
            depth_clip: None,
            scissor: Some(true),
            multisample: None,
            antialiased_line: None,
            forced_samples: 0,
            conservative: 0,
        });
        let issues = draw_state_issues(7, &report);
        let codes: Vec<&str> = issues.iter().map(|issue| issue.code).collect();
        assert_eq!(
            codes,
            [
                "depth-without-attachment",
                "empty-viewport",
                "empty-scissor"
            ]
        );
        assert!(issues.iter().all(|issue| issue.event == 7));
        let relaxed = draw_state_issues_with_depth_rule(7, &report, false);
        let relaxed_codes: Vec<&str> = relaxed.iter().map(|issue| issue.code).collect();
        assert_eq!(relaxed_codes, ["empty-viewport", "empty-scissor"]);

        report.depth = Some(crate::AttachmentReport {
            label: "depth".to_owned(),
            resource: None,
        });
        report.viewport_rects[0].width = 64.0;
        report.scissor_rects[0].right = 32;
        assert!(draw_state_issues(7, &report).is_empty());
    }

    #[test]
    fn vertex_input_issues_report_missing_and_invalid_inputs() {
        let inputs = [
            ShaderInput::new("location=0", "pos"),
            ShaderInput::new("location=1", "uv"),
        ];
        let attributes = [
            VertexAttribute::new("location=0", 0, 16, Some(12)),
            VertexAttribute::new("location=1", 1, 0, Some(8)),
        ];
        let buffers = [VertexBuffer::new(0, 16)];
        let issues = vertex_input_issues(4, &inputs, &attributes, &buffers, AuditSeverity::Error);
        let codes: Vec<&str> = issues.iter().map(|issue| issue.code).collect();
        assert_eq!(codes, ["vertex-stride-too-small", "unbound-vertex-buffer"]);
        assert_eq!(issues[0].severity, AuditSeverity::Error);
        assert_eq!(issues[1].severity, AuditSeverity::Error);
        let issues = vertex_input_issues(4, &inputs, &attributes, &buffers, AuditSeverity::Warning);
        assert_eq!(issues[1].severity, AuditSeverity::Warning);

        let attributes = [VertexAttribute::new("location=0", 0, 0, Some(12))];
        let issues = vertex_input_issues(4, &inputs, &attributes, &buffers, AuditSeverity::Warning);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "missing-vertex-attribute");
    }

    #[test]
    fn unbound_binding_issues_report_samplers_and_arrays() {
        let mut report = DrawReport::new(0, 9, "draw".to_owned());
        let binding = |stage, kind: &'static str, detail: Option<&str>, access| BindingReport {
            stage,
            kind,
            set: 0,
            binding: 1,
            name: "albedo".to_owned(),
            resource: None,
            offset: 0,
            size: None,
            detail: detail.map(str::to_owned),
            access,
        };
        report.bindings = vec![
            binding(
                "fragment",
                "srv",
                Some("unbound"),
                Some(BindingAccess::Read),
            ),
            binding(
                "fragment",
                "uav",
                Some("unbound"),
                Some(BindingAccess::Unused),
            ),
            binding(
                "fragment",
                "sampler",
                Some("unbound"),
                Some(BindingAccess::Read),
            ),
            binding(
                "fragment",
                "sampler",
                Some("default sampler"),
                Some(BindingAccess::Read),
            ),
            BindingReport {
                binding: 2,
                ..binding(
                    "fragment",
                    "srv",
                    Some("array=unbounded unbound"),
                    Some(BindingAccess::Read),
                )
            },
            binding("fragment", "cbuffer", Some("root=0 constants=0000"), None),
            binding("vertex", "srv", Some("view=view:1 missing"), None),
        ];
        let issues = unbound_binding_issues(9, &report);
        assert_eq!(issues.len(), 4);
        assert!(
            issues
                .iter()
                .all(|issue| issue.code == "unbound-shader-binding")
        );
        assert!(issues[0].message.contains("fragment stage srv \"albedo\""));
        assert!(
            issues
                .iter()
                .any(|issue| issue.message.contains("fragment stage sampler \"albedo\""))
        );
        assert!(
            issues
                .iter()
                .filter(|issue| issue.message.contains("fragment stage srv"))
                .count()
                == 2
        );
        assert!(issues[3].message.contains("vertex stage srv \"albedo\""));
    }
}
