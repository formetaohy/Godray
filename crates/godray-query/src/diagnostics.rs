use std::fmt::Write as _;

use godray_model::{DiagnosticMessage, DiagnosticSeverity};
use serde::Serialize;

use crate::adapter::format::quote;

#[derive(Clone, Debug, Default)]
pub struct DiagnosticFilter {
    pub severities: Vec<DiagnosticSeverity>,
    pub categories: Vec<String>,
    pub event: Option<u32>,
}

impl DiagnosticFilter {
    fn matches_scope(&self, message: &DiagnosticMessage) -> bool {
        if !self.severities.is_empty() && !self.severities.contains(&message.severity) {
            return false;
        }
        if let Some(event) = self.event
            && message.event != Some(event)
        {
            return false;
        }
        true
    }

    fn matches(&self, message: &DiagnosticMessage) -> bool {
        if !self.matches_scope(message) {
            return false;
        }
        if !self.categories.is_empty() {
            let category = message.category.to_ascii_lowercase();
            if !self
                .categories
                .iter()
                .any(|filter| filter.eq_ignore_ascii_case(&category))
            {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug)]
pub struct FaultSource {
    pub index: usize,
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub operation: String,
    pub description: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct DiagnosticCounts {
    pub corruption: usize,
    pub error: usize,
    pub warning: usize,
    pub info: usize,
    pub verbose: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiagnosticFaultView {
    pub index: usize,
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub operation: String,
    pub description: String,
    pub diagnostics: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiagnosticView {
    pub index: usize,
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub severity: &'static str,
    pub category: String,
    pub id: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fault: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiagnosticsView {
    pub frame: u32,
    pub total: usize,
    pub counts: DiagnosticCounts,
    pub diagnostics: Vec<DiagnosticView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub faults: Vec<DiagnosticFaultView>,
    #[serde(skip)]
    pub categories: Vec<String>,
    #[serde(skip)]
    pub omitted: usize,
}

impl DiagnosticsView {
    pub fn keep(&mut self, limit: Option<usize>) {
        if let Some(limit) = limit {
            self.omitted = self.diagnostics.len().saturating_sub(limit);
            self.diagnostics.truncate(limit);
        }
    }

    pub fn resolve_categories(
        &self,
        requested: &[String],
    ) -> Result<Vec<String>, crate::listing::UnknownKind> {
        crate::listing::resolve_vocabulary(
            "diagnostic category",
            requested,
            self.categories.clone(),
        )
    }
}

fn matches_fault(message: &DiagnosticMessage, fault: &FaultSource) -> bool {
    message.frame == fault.frame && message.event == fault.event
}

pub fn diagnostics_view(
    frame: u32,
    messages: impl IntoIterator<Item = DiagnosticMessage>,
    faults: &[FaultSource],
    filter: &DiagnosticFilter,
) -> DiagnosticsView {
    let messages = messages.into_iter().collect::<Vec<_>>();
    let mut categories = Vec::new();
    for message in &messages {
        if message
            .frame
            .is_some_and(|message_frame| message_frame != frame)
        {
            continue;
        }
        if !filter.matches_scope(message) {
            continue;
        }
        categories.push(message.category.clone());
    }
    categories.sort_unstable();
    categories.dedup();
    let selected_faults: Vec<&FaultSource> = faults
        .iter()
        .filter(|fault| fault.frame.is_none_or(|value| value == frame))
        .collect();
    let mut diagnostics = Vec::new();
    let mut counts = DiagnosticCounts::default();
    let mut fault_counts = vec![0usize; selected_faults.len()];
    let mut total = 0usize;
    for (index, message) in messages.into_iter().enumerate() {
        if message
            .frame
            .is_some_and(|message_frame| message_frame != frame)
        {
            continue;
        }
        if !filter.matches(&message) {
            continue;
        }
        let fault_position = selected_faults
            .iter()
            .position(|fault| matches_fault(&message, fault));
        let fault = fault_position.map(|position| {
            fault_counts[position] += 1;
            selected_faults[position].index
        });
        total += 1;
        match message.severity {
            DiagnosticSeverity::Corruption => counts.corruption += 1,
            DiagnosticSeverity::Error => counts.error += 1,
            DiagnosticSeverity::Warning => counts.warning += 1,
            DiagnosticSeverity::Info => counts.info += 1,
            DiagnosticSeverity::Verbose => counts.verbose += 1,
        }
        diagnostics.push(DiagnosticView {
            index,
            frame: message.frame,
            event: message.event,
            severity: message.severity.name(),
            category: message.category,
            id: message.id,
            message: message.message,
            fault,
        });
    }
    let faults = selected_faults
        .into_iter()
        .zip(fault_counts)
        .map(|(fault, diagnostic_count)| DiagnosticFaultView {
            index: fault.index,
            frame: fault.frame,
            event: fault.event,
            operation: fault.operation.clone(),
            description: fault.description.clone(),
            diagnostics: diagnostic_count,
        })
        .collect();
    DiagnosticsView {
        frame,
        total,
        counts,
        diagnostics,
        faults,
        categories,
        omitted: 0,
    }
}

pub fn diagnostics_text(view: &DiagnosticsView) -> String {
    let mut out = format!(
        "diagnostics {} frame={} corruption={} error={} warning={} info={} verbose={}\n",
        view.total,
        view.frame,
        view.counts.corruption,
        view.counts.error,
        view.counts.warning,
        view.counts.info,
        view.counts.verbose
    );
    for diagnostic in &view.diagnostics {
        let _ = writeln!(
            out,
            "diagnostic index={} frame={} event={} severity={} category={} id={} fault={} message={}",
            diagnostic.index,
            diagnostic
                .frame
                .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            diagnostic
                .event
                .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            diagnostic.severity,
            quote(&diagnostic.category),
            quote(&diagnostic.id),
            diagnostic
                .fault
                .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            quote(&diagnostic.message)
        );
    }
    for fault in &view.faults {
        let _ = writeln!(
            out,
            "diagnostic-fault index={} frame={} event={} operation={} description={} diagnostics={}",
            fault.index,
            fault
                .frame
                .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            fault
                .event
                .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            quote(&fault.operation),
            quote(&fault.description),
            fault.diagnostics
        );
    }
    if view.omitted > 0 {
        let _ = writeln!(out, "more diagnostics={}", view.omitted);
    }
    out
}
