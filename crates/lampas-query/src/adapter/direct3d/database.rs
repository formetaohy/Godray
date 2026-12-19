use std::fmt::Write as _;

use lampas_direct3d::file::Capture;
use lampas_model::direct3d as md;

use crate::adapter::format::quote;

fn key_text(key: &[u8]) -> String {
    if !key.is_empty() && key.iter().all(|byte| (0x20..0x7f).contains(byte)) {
        let text = std::str::from_utf8(key).expect("printable ascii is valid utf-8");
        quote(text)
    } else {
        let mut out = String::from("0x");
        for byte in key {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }
}

fn optional_key_text(key: Option<&Vec<u8>>) -> String {
    key.map_or_else(|| "-".to_owned(), |key| key_text(key))
}

fn groups_text(groups: &[md::StateObjectDatabaseGroup]) -> String {
    if groups.is_empty() {
        return "-".to_owned();
    }
    groups
        .iter()
        .map(|group| format!("{}@{}", key_text(&group.key), group.version))
        .collect::<Vec<_>>()
        .join(",")
}

fn pipeline_summary(pipeline: &md::PipelineDesc) -> String {
    match pipeline {
        md::PipelineDesc::Graphics(graphics) => format!(
            "graphics(vs={},ps={},ds={},hs={},gs={},root={})",
            graphics.vs.len(),
            graphics.ps.len(),
            graphics.ds.len(),
            graphics.hs.len(),
            graphics.gs.len(),
            graphics
                .root_signature
                .map_or_else(|| "-".to_owned(), |root| root.raw().to_string())
        ),
        md::PipelineDesc::Compute(compute) => format!(
            "compute(cs={},root={})",
            compute.cs.len(),
            compute
                .root_signature
                .map_or_else(|| "-".to_owned(), |root| root.raw().to_string())
        ),
        md::PipelineDesc::Stream(stream) => {
            format!("stream(subobjects={})", stream.subobjects.len())
        }
    }
}

fn state_object_summary(state_object: &md::StateObjectDesc) -> String {
    let mut libraries = 0usize;
    let mut exports = 0usize;
    let mut hit_groups = 0usize;
    let mut work_graphs = 0usize;
    let mut programs = 0usize;
    for subobject in &state_object.subobjects {
        match subobject {
            md::StateSubobject::DxilLibrary { exports: names, .. } => {
                libraries += 1;
                exports += names.len();
            }
            md::StateSubobject::HitGroup { .. } => hit_groups += 1,
            md::StateSubobject::WorkGraph { .. } => work_graphs += 1,
            md::StateSubobject::GenericProgram { .. }
            | md::StateSubobject::PartialGraphicsProgram { .. }
            | md::StateSubobject::MlirProgram { .. } => programs += 1,
            _ => {}
        }
    }
    format!(
        "type={} roots={} subobjects={} libraries={libraries} exports={exports} hitGroups={hit_groups} workGraphs={work_graphs} programs={programs}",
        state_object.object_type,
        state_object.roots.len(),
        state_object.subobjects.len()
    )
}

fn optional_object_text(object: Option<lampas_core::ObjectId>) -> String {
    object.map_or_else(|| "-".to_owned(), |id| id.raw().to_string())
}

pub fn databases_text(capture: &Capture) -> String {
    let mut out = format!("databases {}\n", capture.state_object_databases.len());
    if let Some(config) = &capture.state_object_database_capture {
        let _ = writeln!(
            out,
            "database-capture enabled={} path={}",
            if config.enabled { 1 } else { 0 },
            config.path.as_deref().map_or_else(|| "-".to_owned(), quote)
        );
    }
    for (id, database) in &capture.state_object_databases {
        let journal_mode = database
            .desc
            .journal_mode
            .map_or_else(|| "-".to_owned(), |value| value.to_string());
        let busy_timeout = database
            .desc
            .busy_timeout_ms
            .map_or_else(|| "-".to_owned(), |value| value.to_string());
        let _ = writeln!(
            out,
            "database {} path={} flags={:#x} journalMode={journal_mode} busyTimeoutMs={busy_timeout} operations={}",
            id.raw(),
            quote(&database.path),
            database.desc.flags,
            database.operations.len()
        );
        for (index, operation) in database.operations.iter().enumerate() {
            let prefix = format!("operation database={} index={index}", id.raw());
            match operation {
                md::StateObjectDatabaseOperation::SetApplicationDesc { application } => {
                    let app_id = application.app_id.map_or_else(
                        || "-".to_owned(),
                        |app_id| {
                            let mut text = String::from("0x");
                            for byte in app_id {
                                let _ = write!(text, "{byte:02x}");
                            }
                            text
                        },
                    );
                    let _ = writeln!(
                        out,
                        "{prefix} kind=set-application executable={} name={} version={} engine={} engineVersion={} appId={app_id}",
                        quote(&application.executable),
                        quote(&application.name),
                        application.version,
                        quote(&application.engine),
                        application.engine_version
                    );
                }
                md::StateObjectDatabaseOperation::StorePipelineStateDesc {
                    key,
                    version,
                    pipeline,
                } => {
                    let _ = writeln!(
                        out,
                        "{prefix} kind=store-pipeline key={} version={version} pipeline={}",
                        key_text(key),
                        pipeline_summary(pipeline)
                    );
                }
                md::StateObjectDatabaseOperation::StorePipelineStateDesc1 { groups, pipeline } => {
                    let _ = writeln!(
                        out,
                        "{prefix} kind=store-pipeline-groups groups={} pipeline={}",
                        groups_text(groups),
                        pipeline_summary(pipeline)
                    );
                }
                md::StateObjectDatabaseOperation::StoreStateObjectDesc {
                    key,
                    version,
                    state_object,
                    parent_key,
                } => {
                    let _ = writeln!(
                        out,
                        "{prefix} kind=store-state-object key={} version={version} parent={} stateObject={}",
                        key_text(key),
                        optional_key_text(parent_key.as_ref()),
                        state_object_summary(state_object)
                    );
                }
                md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
                    groups,
                    state_object,
                    parent_group_key,
                    created_object,
                    grow_from_object,
                } => {
                    let _ = writeln!(
                        out,
                        "{prefix} kind=store-state-object-groups groups={} parentGroup={} created={} growFrom={} stateObject={}",
                        groups_text(groups),
                        optional_key_text(parent_group_key.as_ref()),
                        optional_object_text(*created_object),
                        optional_object_text(*grow_from_object),
                        state_object_summary(state_object)
                    );
                }
                md::StateObjectDatabaseOperation::BeginTransaction { kind } => {
                    let _ = writeln!(out, "{prefix} kind=begin-transaction type={kind}");
                }
                md::StateObjectDatabaseOperation::CommitTransaction => {
                    let _ = writeln!(out, "{prefix} kind=commit-transaction");
                }
                md::StateObjectDatabaseOperation::RollbackTransaction => {
                    let _ = writeln!(out, "{prefix} kind=rollback-transaction");
                }
                md::StateObjectDatabaseOperation::Checkpoint {
                    mode,
                    journal_mode,
                    previous_journal_mode,
                } => {
                    let previous = previous_journal_mode
                        .map_or_else(|| "-".to_owned(), |previous| previous.to_string());
                    let _ = writeln!(
                        out,
                        "{prefix} kind=checkpoint mode={mode} journalMode={journal_mode} previousJournalMode={previous}"
                    );
                }
            }
        }
    }
    out
}
