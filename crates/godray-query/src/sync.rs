use std::fmt::Write as _;

use godray_core::ObjectId;
use serde::Serialize;

use crate::adapter::format::quote;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SyncOperation {
    pub event: u32,
    pub kind: &'static str,
    pub command: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::serde_support::option_object_id"
    )]
    pub resource: Option<ObjectId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_access: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_access_3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_access: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_access_3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_family: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_family: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flags: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl SyncOperation {
    pub fn new(event: u32, kind: &'static str, command: String) -> Self {
        Self {
            event,
            kind,
            command,
            resource: None,
            resource_kind: None,
            resource_name: None,
            range: None,
            before: None,
            after: None,
            source_stage: None,
            source_access: None,
            source_access_3: None,
            destination_stage: None,
            destination_access: None,
            destination_access_3: None,
            source_family: None,
            destination_family: None,
            flags: None,
            detail: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SyncDiagnostic {
    pub event: u32,
    pub kind: &'static str,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::serde_support::option_object_id"
    )]
    pub resource: Option<ObjectId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared: Option<String>,
    pub message: String,
}

impl SyncDiagnostic {
    pub fn new(
        event: u32,
        kind: &'static str,
        resource: Option<ObjectId>,
        expected: Option<String>,
        declared: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            event,
            kind,
            resource,
            resource_kind: None,
            resource_name: None,
            expected,
            declared,
            message: message.into(),
        }
    }

    pub fn with_resource(mut self, kind: Option<String>, name: Option<String>) -> Self {
        self.resource_kind = kind;
        self.resource_name = name;
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncFilter {
    pub resource: Option<u32>,
    pub event: Option<u32>,
    pub from: Option<u32>,
    pub to: Option<u32>,
    pub layout: Option<String>,
}

impl SyncFilter {
    fn matches_scope(&self, event: u32, resource: Option<ObjectId>) -> bool {
        self.resource
            .is_none_or(|expected| resource.is_some_and(|candidate| candidate.raw() == expected))
            && self.event.is_none_or(|expected| event == expected)
            && self.from.is_none_or(|from| event >= from)
            && self.to.is_none_or(|to| event <= to)
    }

    fn matches_operation(&self, row: &SyncOperation) -> bool {
        if !self.matches_scope(row.event, row.resource) {
            return false;
        }
        if let Some(layout) = self.layout.as_deref() {
            let matches = [row.before.as_deref(), row.after.as_deref()]
                .into_iter()
                .any(|value| value.is_some_and(|value| value.eq_ignore_ascii_case(layout)));
            if !matches {
                return false;
            }
        }
        true
    }

    fn matches_diagnostic(&self, row: &SyncDiagnostic) -> bool {
        if !self.matches_scope(row.event, row.resource) {
            return false;
        }
        if let Some(layout) = self.layout.as_deref() {
            let matches = [row.expected.as_deref(), row.declared.as_deref()]
                .into_iter()
                .any(|value| value.is_some_and(|value| value.eq_ignore_ascii_case(layout)));
            if !matches {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    pub frame: u32,
    pub operations: Vec<SyncOperation>,
    pub diagnostics: Vec<SyncDiagnostic>,
    #[serde(skip)]
    pub totals: (usize, usize),
    #[serde(skip)]
    pub omitted: String,
}

impl SyncReport {
    pub fn new(frame: u32) -> Self {
        Self {
            frame,
            operations: Vec::new(),
            diagnostics: Vec::new(),
            totals: (0, 0),
            omitted: String::new(),
        }
    }

    fn recount(&mut self) {
        self.totals = (self.operations.len(), self.diagnostics.len());
    }

    pub fn filtered(mut self, filter: &SyncFilter) -> Self {
        self.operations.retain(|row| filter.matches_operation(row));
        self.diagnostics
            .retain(|row| filter.matches_diagnostic(row));
        self.recount();
        self
    }

    pub fn kinds(&self) -> Vec<String> {
        let mut kinds = self
            .operations
            .iter()
            .map(|row| row.kind.to_owned())
            .collect::<Vec<_>>();
        kinds.sort_unstable();
        kinds.dedup();
        kinds
    }

    pub fn keep(&mut self, limit: Option<usize>) -> String {
        self.recount();
        let mut counts = Vec::new();
        if let Some(limit) = limit {
            counts.push(("operations", self.operations.len().saturating_sub(limit)));
            counts.push(("diagnostics", self.diagnostics.len().saturating_sub(limit)));
            self.operations.truncate(limit);
            self.diagnostics.truncate(limit);
        }
        self.omitted = crate::listing::more(&counts);
        self.omitted.clone()
    }

    pub fn resolve_kinds(
        mut self,
        requested: &[String],
    ) -> Result<Self, crate::listing::UnknownKind> {
        if requested.is_empty() {
            return Ok(self);
        }
        let selected =
            crate::listing::resolve_vocabulary("sync operation kind", requested, self.kinds())?;
        self.operations
            .retain(|row| selected.iter().any(|kind| *kind == row.kind));
        self.recount();
        Ok(self)
    }

    pub fn text(&self) -> String {
        let mut out = format!(
            "sync frame={} operations={} diagnostics={}\n",
            self.frame, self.totals.0, self.totals.1
        );
        for row in &self.operations {
            let _ = write!(out, "op event={} kind={}", row.event, row.kind);
            if let Some(resource) = row.resource {
                let _ = write!(out, " resource={}", resource.raw());
            }
            if let Some(kind) = &row.resource_kind {
                let _ = write!(out, " resource_kind={}", quote(kind));
            }
            if let Some(name) = row.resource_name.as_deref().filter(|name| !name.is_empty()) {
                let _ = write!(out, " name={}", quote(name));
            }
            if let Some(range) = &row.range {
                let _ = write!(out, " range={}", quote(range));
            }
            for (key, value) in [
                ("before", &row.before),
                ("after", &row.after),
                ("source_stage", &row.source_stage),
                ("source_access", &row.source_access),
                ("source_access_3", &row.source_access_3),
                ("destination_stage", &row.destination_stage),
                ("destination_access", &row.destination_access),
                ("destination_access_3", &row.destination_access_3),
            ] {
                if let Some(value) = value {
                    let _ = write!(out, " {key}={}", quote(value));
                }
            }
            if let Some(family) = row.source_family {
                let _ = write!(out, " source_family={family}");
            }
            if let Some(family) = row.destination_family {
                let _ = write!(out, " destination_family={family}");
            }
            if let Some(flags) = &row.flags {
                let _ = write!(out, " flags={}", quote(flags));
            }
            if let Some(detail) = &row.detail {
                let _ = write!(out, " detail={}", quote(detail));
            }
            let _ = writeln!(out, " command={}", quote(&row.command));
        }
        for row in &self.diagnostics {
            let _ = write!(out, "diagnostic event={} kind={}", row.event, row.kind);
            if let Some(resource) = row.resource {
                let _ = write!(out, " resource={}", resource.raw());
            }
            if let Some(kind) = &row.resource_kind {
                let _ = write!(out, " resource_kind={}", quote(kind));
            }
            if let Some(name) = row.resource_name.as_deref().filter(|name| !name.is_empty()) {
                let _ = write!(out, " name={}", quote(name));
            }
            if let Some(expected) = &row.expected {
                let _ = write!(out, " expected={}", quote(expected));
            }
            if let Some(declared) = &row.declared {
                let _ = write!(out, " declared={}", quote(declared));
            }
            let _ = writeln!(out, " message={}", quote(&row.message));
        }
        out.push_str(&self.omitted);
        out
    }
}

pub(crate) fn flags_u32(mask: u32, table: &[(u32, &'static str)]) -> Option<String> {
    if mask == 0 {
        return None;
    }
    let mut text = String::new();
    let mut remaining = mask;
    for (bit, name) in table {
        if *bit != 0 && remaining & *bit == *bit {
            if !text.is_empty() {
                text.push('|');
            }
            text.push_str(name);
            remaining &= !*bit;
        }
    }
    if remaining != 0 {
        if !text.is_empty() {
            text.push('|');
        }
        let _ = write!(text, "{remaining:#x}");
    }
    Some(text)
}

pub(crate) fn flags_name(mask: u64, table: &[(u64, &'static str)]) -> Option<String> {
    if mask == 0 {
        return None;
    }
    let mut text = String::new();
    let mut remaining = mask;
    for (bit, name) in table {
        if *bit != 0 && remaining & *bit == *bit {
            if !text.is_empty() {
                text.push('|');
            }
            text.push_str(name);
            remaining &= !*bit;
        }
    }
    if remaining != 0 {
        if !text.is_empty() {
            text.push('|');
        }
        let _ = write!(text, "{remaining:#x}");
    }
    Some(text)
}
