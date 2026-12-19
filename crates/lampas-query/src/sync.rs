use std::fmt::Write as _;

use lampas_core::ObjectId;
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
    pub destination_stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_access: Option<String>,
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
            destination_stage: None,
            destination_access: None,
            source_family: None,
            destination_family: None,
            flags: None,
            detail: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    pub frame: u32,
    pub operations: Vec<SyncOperation>,
}

impl SyncReport {
    pub fn filtered(mut self, resource: Option<u32>, event: Option<u32>) -> Self {
        self.operations.retain(|row| {
            resource.is_none_or(|resource| {
                row.resource
                    .is_some_and(|candidate| candidate.raw() == resource)
            }) && event.is_none_or(|event| row.event == event)
        });
        self
    }

    pub fn text(&self) -> String {
        let mut out = format!(
            "sync frame={} operations={}\n",
            self.frame,
            self.operations.len()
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
                ("destination_stage", &row.destination_stage),
                ("destination_access", &row.destination_access),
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
