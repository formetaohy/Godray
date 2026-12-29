use std::fmt::Write as _;

use godray_core::ObjectId;
use godray_model::capability::CapabilityDiagnostic;
use serde::Serialize;

use crate::adapter::format::quote;
use crate::diagnostics::DiagnosticsView;
use crate::pass_graph::UnusedTarget;
use crate::shader_interface::InterfaceFinding;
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
    #[serde(skip)]
    pub omitted: usize,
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
            omitted: 0,
        }
    }

    pub fn keep(&mut self, limit: Option<usize>) {
        if let Some(limit) = limit {
            self.omitted = self.findings.len().saturating_sub(limit);
            self.findings.truncate(limit);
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
    pub interfaces: &'a [InterfaceFinding],
    pub geometry: &'a [crate::geometry::GeometryIssue],
    pub pipeline: &'a [crate::PipelineIssue],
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
            godray_model::capability::CapabilitySeverity::Info => AuditSeverity::Info,
            godray_model::capability::CapabilitySeverity::Warning => AuditSeverity::Warning,
            godray_model::capability::CapabilitySeverity::Error => AuditSeverity::Error,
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
    for finding in input.interfaces {
        let severity = match finding.code {
            "type-mismatch" | "interpolation-mismatch" => AuditSeverity::Error,
            "missing-output" => AuditSeverity::Warning,
            _ => AuditSeverity::Info,
        };
        findings.push(AuditFinding::new(
            severity,
            "shader-interface",
            Some(finding.event),
            finding.code,
            format!("{}: {}", finding.key, finding.message),
        ));
    }
    for issue in input.geometry {
        let severity = match issue.code {
            "empty-draw" | "degenerate-primitives" => AuditSeverity::Info,
            _ => AuditSeverity::Warning,
        };
        findings.push(AuditFinding::new(
            severity,
            "geometry",
            Some(issue.event),
            issue.code,
            issue.message.clone(),
        ));
    }
    for issue in input.pipeline {
        let severity = match issue.code {
            "unbound-vertex-buffer" | "vertex-stride-too-small" => AuditSeverity::Error,
            _ => AuditSeverity::Warning,
        };
        findings.push(AuditFinding::new(
            severity,
            "pipeline",
            Some(issue.event),
            issue.code,
            issue.message.clone(),
        ));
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
        omitted: 0,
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
    if report.omitted > 0 {
        let _ = writeln!(out, "more findings={}", report.omitted);
    }
    out
}
