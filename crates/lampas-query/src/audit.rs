use std::fmt::Write as _;

use lampas_core::ObjectId;
use lampas_model::capability::CapabilityDiagnostic;
use serde::Serialize;

use crate::adapter::format::quote;
use crate::diagnostics::DiagnosticsView;
use crate::pass_graph::UnusedTarget;
use crate::sync::SyncReport;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuditSeverity {
    Info,
    Warning,
    Error,
    Critical,
}

impl AuditSeverity {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuditFinding {
    pub severity: AuditSeverity,
    pub category: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<u32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::serde_support::option_object_id"
    )]
    pub resource: Option<ObjectId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,
    pub code: String,
    pub message: String,
}

impl AuditFinding {
    fn new(
        severity: AuditSeverity,
        category: &'static str,
        event: Option<u32>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            category,
            event,
            resource: None,
            resource_kind: None,
            resource_name: None,
            code: code.into(),
            message: message.into(),
        }
    }

    fn with_resource(
        mut self,
        resource: ObjectId,
        kind: Option<String>,
        name: Option<String>,
    ) -> Self {
        self.resource = Some(resource);
        self.resource_kind = kind;
        self.resource_name = name;
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AuditCounts {
    pub critical: usize,
    pub error: usize,
    pub warning: usize,
    pub info: usize,
}

impl AuditCounts {
    pub fn count_at_or_above(&self, severity: AuditSeverity) -> usize {
        match severity {
            AuditSeverity::Info => self.critical + self.error + self.warning + self.info,
            AuditSeverity::Warning => self.critical + self.error + self.warning,
            AuditSeverity::Error => self.critical + self.error,
            AuditSeverity::Critical => self.critical,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuditReport {
    pub frame: u32,
    pub total: usize,
    pub counts: AuditCounts,
    pub findings: Vec<AuditFinding>,
}

impl AuditReport {
    pub fn count_at_or_above(&self, severity: AuditSeverity) -> usize {
        self.counts.count_at_or_above(severity)
    }

    pub fn filtered(&self, minimum: AuditSeverity) -> Self {
        let findings: Vec<AuditFinding> = self
            .findings
            .iter()
            .filter(|finding| finding.severity >= minimum)
            .cloned()
            .collect();
        let mut counts = AuditCounts::default();
        for finding in &findings {
            match finding.severity {
                AuditSeverity::Critical => counts.critical += 1,
                AuditSeverity::Error => counts.error += 1,
                AuditSeverity::Warning => counts.warning += 1,
                AuditSeverity::Info => counts.info += 1,
            }
        }
        Self {
            frame: self.frame,
            total: findings.len(),
            counts,
            findings,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AuditInput<'a> {
    pub diagnostics: &'a DiagnosticsView,
    pub sync: &'a SyncReport,
    pub unused: &'a [UnusedTarget],
    pub capture_warnings: &'a [String],
    pub blockers: &'a [String],
    pub frame_warnings: &'a [String],
    pub capabilities: &'a [CapabilityDiagnostic],
}

fn diagnostic_severity(name: &str) -> AuditSeverity {
    match name {
        "corruption" => AuditSeverity::Critical,
        "error" => AuditSeverity::Error,
        "warning" => AuditSeverity::Warning,
        _ => AuditSeverity::Info,
    }
}

fn finding_order(left: &AuditFinding, right: &AuditFinding) -> std::cmp::Ordering {
    right
        .severity
        .cmp(&left.severity)
        .then_with(|| left.category.cmp(right.category))
        .then_with(|| {
            left.event
                .unwrap_or(u32::MAX)
                .cmp(&right.event.unwrap_or(u32::MAX))
        })
        .then_with(|| {
            left.resource
                .map(ObjectId::raw)
                .unwrap_or(u32::MAX)
                .cmp(&right.resource.map(ObjectId::raw).unwrap_or(u32::MAX))
        })
        .then_with(|| left.code.cmp(&right.code))
        .then_with(|| left.message.cmp(&right.message))
}

pub fn audit_report(frame: u32, input: AuditInput<'_>) -> AuditReport {
    let mut findings = Vec::new();
    for blocker in input.blockers {
        findings.push(AuditFinding::new(
            AuditSeverity::Error,
            "blocker",
            None,
            "blocker",
            blocker.clone(),
        ));
    }
    for warning in input.capture_warnings {
        findings.push(AuditFinding::new(
            AuditSeverity::Warning,
            "capture-warning",
            None,
            "warning",
            warning.clone(),
        ));
    }
    for warning in input.frame_warnings {
        findings.push(AuditFinding::new(
            AuditSeverity::Warning,
            "frame-warning",
            None,
            "warning",
            warning.clone(),
        ));
    }
    for diagnostic in input.capabilities {
        let severity = match diagnostic.severity {
            lampas_model::capability::CapabilitySeverity::Info => AuditSeverity::Info,
            lampas_model::capability::CapabilitySeverity::Warning => AuditSeverity::Warning,
            lampas_model::capability::CapabilitySeverity::Error => AuditSeverity::Error,
        };
        findings.push(AuditFinding::new(
            severity,
            "replay-capability",
            None,
            format!("{}.{}", diagnostic.code, diagnostic.capability),
            diagnostic.message.clone(),
        ));
    }
    for diagnostic in &input.diagnostics.diagnostics {
        let code = if diagnostic.id.is_empty() {
            diagnostic.category.clone()
        } else {
            diagnostic.id.clone()
        };
        findings.push(AuditFinding::new(
            diagnostic_severity(diagnostic.severity),
            "diagnostic",
            diagnostic.event,
            code,
            diagnostic.message.clone(),
        ));
    }
    for fault in &input.diagnostics.faults {
        findings.push(AuditFinding::new(
            AuditSeverity::Critical,
            "fault",
            fault.event,
            fault.operation.clone(),
            fault.description.clone(),
        ));
    }
    for diagnostic in &input.sync.diagnostics {
        let finding = AuditFinding::new(
            AuditSeverity::Error,
            "sync",
            Some(diagnostic.event),
            diagnostic.kind,
            diagnostic.message.clone(),
        );
        findings.push(match diagnostic.resource {
            Some(resource) => finding.with_resource(
                resource,
                diagnostic.resource_kind.clone(),
                diagnostic.resource_name.clone(),
            ),
            None => finding,
        });
    }
    for target in input.unused {
        let label = if target.name.is_empty() {
            format!("{}#{}", target.kind, target.resource.raw())
        } else {
            format!("{} \"{}\"", target.kind, target.name)
        };
        findings.push(
            AuditFinding::new(
                AuditSeverity::Warning,
                "unused-target",
                Some(target.event),
                "unused",
                format!(
                    "{label} written by event {} is never read before the frame ends",
                    target.event
                ),
            )
            .with_resource(
                target.resource,
                Some(target.kind.clone()),
                (!target.name.is_empty()).then(|| target.name.clone()),
            ),
        );
    }
    findings.sort_by(finding_order);
    let mut counts = AuditCounts::default();
    for finding in &findings {
        match finding.severity {
            AuditSeverity::Critical => counts.critical += 1,
            AuditSeverity::Error => counts.error += 1,
            AuditSeverity::Warning => counts.warning += 1,
            AuditSeverity::Info => counts.info += 1,
        }
    }
    AuditReport {
        frame,
        total: findings.len(),
        counts,
        findings,
    }
}

pub fn audit_text(report: &AuditReport) -> String {
    let mut out = format!(
        "audit frame={} findings={} critical={} error={} warning={} info={}\n",
        report.frame,
        report.total,
        report.counts.critical,
        report.counts.error,
        report.counts.warning,
        report.counts.info
    );
    for finding in &report.findings {
        let _ = write!(
            out,
            "finding severity={} category={} event={} resource={}",
            finding.severity.name(),
            finding.category,
            finding
                .event
                .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            finding
                .resource
                .map_or_else(|| "-".to_owned(), |value| value.raw().to_string())
        );
        if let Some(kind) = &finding.resource_kind {
            let _ = write!(out, " resource_kind={}", quote(kind));
        }
        if let Some(name) = finding
            .resource_name
            .as_deref()
            .filter(|name| !name.is_empty())
        {
            let _ = write!(out, " name={}", quote(name));
        }
        let _ = writeln!(
            out,
            " code={} message={}",
            quote(&finding.code),
            quote(&finding.message)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::{DiagnosticCounts, DiagnosticFaultView, DiagnosticView};
    use crate::sync::SyncDiagnostic;

    fn diagnostic(index: usize, severity: &'static str, event: u32) -> DiagnosticView {
        DiagnosticView {
            index,
            frame: Some(3),
            event: Some(event),
            severity,
            category: "validation".to_owned(),
            id: format!("VUID-{index}"),
            message: format!("diagnostic {index}"),
            fault: None,
        }
    }

    #[test]
    fn report_maps_sources_sorts_by_severity_and_filters_by_minimum() {
        let diagnostics = DiagnosticsView {
            frame: 3,
            total: 2,
            counts: DiagnosticCounts {
                corruption: 1,
                error: 0,
                warning: 1,
                info: 0,
                verbose: 0,
            },
            diagnostics: vec![diagnostic(0, "warning", 4), diagnostic(1, "corruption", 2)],
            faults: vec![DiagnosticFaultView {
                index: 7,
                frame: Some(3),
                event: Some(5),
                operation: "DeviceRemovedEvent".to_owned(),
                description: "device removed".to_owned(),
                diagnostics: 0,
            }],
        };
        let sync = SyncReport {
            frame: 3,
            operations: Vec::new(),
            diagnostics: vec![
                SyncDiagnostic::new(
                    6,
                    "layout-mismatch",
                    Some(ObjectId::from_raw(9)),
                    Some("COLOR_ATTACHMENT_OPTIMAL".to_owned()),
                    Some("SHADER_READ_ONLY_OPTIMAL".to_owned()),
                    "layout mismatch",
                )
                .with_resource(Some("texture".to_owned()), Some("albedo".to_owned())),
            ],
        };
        let unused = vec![UnusedTarget {
            resource: ObjectId::from_raw(4),
            kind: "texture".to_owned(),
            name: "depth".to_owned(),
            event: 8,
            pass_event: Some(7),
            access: crate::Access::Write,
        }];
        let blockers = vec!["blocked feature".to_owned()];
        let capture_warnings = vec!["capture warning".to_owned()];
        let frame_warnings = vec!["frame warning".to_owned()];
        let capabilities = vec![CapabilityDiagnostic::risk(
            lampas_core::GraphicsApi::Vulkan,
            "shader-split-barrier",
            "VK_EXT_shader_split_barrier",
            lampas_model::capability::CapabilityAction::ClearFeature,
            "capability risk",
        )];
        let input = AuditInput {
            diagnostics: &diagnostics,
            sync: &sync,
            unused: &unused,
            capture_warnings: &capture_warnings,
            blockers: &blockers,
            frame_warnings: &frame_warnings,
            capabilities: &capabilities,
        };
        let report = audit_report(3, input);
        assert_eq!(report.total, 9);
        assert_eq!(report.counts.critical, 2);
        assert_eq!(report.counts.error, 2);
        assert_eq!(report.counts.warning, 4);
        assert_eq!(report.counts.info, 1);
        assert!(report.findings.iter().any(|finding| {
            finding.category == "replay-capability"
                && finding.code == "replay-capability-risk.shader-split-barrier"
                && finding.severity == AuditSeverity::Info
        }));
        assert!(report.findings.windows(2).all(|pair| {
            pair[0].severity >= pair[1].severity
                && (pair[0].severity != pair[1].severity || pair[0].category <= pair[1].category)
        }));
        assert_eq!(report.count_at_or_above(AuditSeverity::Error), 4);
        let warning = report.filtered(AuditSeverity::Warning);
        assert_eq!(warning.total, 8);
        assert_eq!(warning.counts.error, 2);
        let error = report.filtered(AuditSeverity::Error);
        assert_eq!(error.total, 4);
        assert!(
            error
                .findings
                .iter()
                .all(|f| f.severity >= AuditSeverity::Error)
        );
        let text = audit_text(&error);
        assert!(text.starts_with("audit frame=3 findings=4 critical=2 error=2 warning=0 info=0\n"));
        assert!(text.contains("category=fault"));
        assert!(text.contains("category=sync"));
        assert!(text.contains("resource_kind=texture name=albedo"));
        let json = serde_json::to_value(&error).unwrap();
        assert_eq!(json["findings"][0]["severity"], "critical");
        assert_eq!(json["counts"]["error"], 2);
    }
}
