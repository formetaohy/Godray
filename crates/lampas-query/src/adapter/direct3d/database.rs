use std::fmt::Write as _;

use lampas_direct3d::file::Capture;
use lampas_model::direct3d as md;

use crate::adapter::format::quote;
use crate::view::{
    DatabaseApplicationView, DatabaseCaptureView, DatabaseGroupView, DatabaseOperationView,
    DatabasePipelineView, DatabaseStateObjectView, DatabaseView, DatabasesView,
};

fn key_hex(key: &[u8]) -> String {
    let mut out = String::from("0x");
    for byte in key {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn key_value(key: &[u8]) -> String {
    if !key.is_empty() && key.iter().all(|byte| (0x20..0x7f).contains(byte)) {
        std::str::from_utf8(key)
            .expect("printable ascii is valid utf-8")
            .to_owned()
    } else {
        key_hex(key)
    }
}

fn key_text(key: &[u8]) -> String {
    if !key.is_empty() && key.iter().all(|byte| (0x20..0x7f).contains(byte)) {
        let text = std::str::from_utf8(key).expect("printable ascii is valid utf-8");
        quote(text)
    } else {
        key_hex(key)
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

fn pipeline_view(pipeline: &md::PipelineDesc) -> DatabasePipelineView {
    match pipeline {
        md::PipelineDesc::Graphics(graphics) => DatabasePipelineView {
            kind: "graphics".to_owned(),
            detail: format!(
                "vs={},ps={},ds={},hs={},gs={},root={}",
                graphics.vs.len(),
                graphics.ps.len(),
                graphics.ds.len(),
                graphics.hs.len(),
                graphics.gs.len(),
                graphics
                    .root_signature
                    .map_or_else(|| "-".to_owned(), |root| root.raw().to_string())
            ),
        },
        md::PipelineDesc::Compute(compute) => DatabasePipelineView {
            kind: "compute".to_owned(),
            detail: format!(
                "cs={},root={}",
                compute.cs.len(),
                compute
                    .root_signature
                    .map_or_else(|| "-".to_owned(), |root| root.raw().to_string())
            ),
        },
        md::PipelineDesc::Stream(stream) => DatabasePipelineView {
            kind: "stream".to_owned(),
            detail: format!("subobjects={}", stream.subobjects.len()),
        },
    }
}

fn pipeline_summary(pipeline: &md::PipelineDesc) -> String {
    let view = pipeline_view(pipeline);
    format!("{}({})", view.kind, view.detail)
}

fn state_object_view(state_object: &md::StateObjectDesc) -> DatabaseStateObjectView {
    let mut view = DatabaseStateObjectView {
        object_type: state_object.object_type,
        roots: state_object.roots.len(),
        subobjects: state_object.subobjects.len(),
        libraries: 0,
        exports: 0,
        hit_groups: 0,
        work_graphs: 0,
        programs: 0,
    };
    for subobject in &state_object.subobjects {
        match subobject {
            md::StateSubobject::DxilLibrary { exports: names, .. } => {
                view.libraries += 1;
                view.exports += names.len();
            }
            md::StateSubobject::HitGroup { .. } => view.hit_groups += 1,
            md::StateSubobject::WorkGraph { .. } => view.work_graphs += 1,
            md::StateSubobject::GenericProgram { .. }
            | md::StateSubobject::PartialGraphicsProgram { .. }
            | md::StateSubobject::MlirProgram { .. } => view.programs += 1,
            _ => {}
        }
    }
    view
}

fn state_object_summary(state_object: &md::StateObjectDesc) -> String {
    let view = state_object_view(state_object);
    format!(
        "type={} roots={} subobjects={} libraries={} exports={} hitGroups={} workGraphs={} programs={}",
        view.object_type,
        view.roots,
        view.subobjects,
        view.libraries,
        view.exports,
        view.hit_groups,
        view.work_graphs,
        view.programs
    )
}

fn optional_object_text(object: Option<lampas_core::ObjectId>) -> String {
    object.map_or_else(|| "-".to_owned(), |id| id.raw().to_string())
}

fn groups_view(groups: &[md::StateObjectDatabaseGroup]) -> Vec<DatabaseGroupView> {
    groups
        .iter()
        .map(|group| DatabaseGroupView {
            key: key_value(&group.key),
            version: group.version,
        })
        .collect()
}

fn operation_view(
    index: usize,
    operation: &md::StateObjectDatabaseOperation,
) -> DatabaseOperationView {
    let mut view = DatabaseOperationView {
        index,
        kind: String::new(),
        application: None,
        key: None,
        version: None,
        groups: None,
        pipeline: None,
        state_object: None,
        parent: None,
        parent_group: None,
        created: None,
        grow_from: None,
        transaction_type: None,
        mode: None,
        journal_mode: None,
        previous_journal_mode: None,
    };
    match operation {
        md::StateObjectDatabaseOperation::SetApplicationDesc { application } => {
            view.kind = "set-application".to_owned();
            view.application = Some(DatabaseApplicationView {
                executable: application.executable.clone(),
                name: application.name.clone(),
                version: application.version,
                engine: application.engine.clone(),
                engine_version: application.engine_version,
                app_id: application.app_id.map(|value| key_hex(&value)),
            });
        }
        md::StateObjectDatabaseOperation::StorePipelineStateDesc {
            key,
            version,
            pipeline,
        } => {
            view.kind = "store-pipeline".to_owned();
            view.key = Some(key_value(key));
            view.version = Some(*version);
            view.pipeline = Some(pipeline_view(pipeline));
        }
        md::StateObjectDatabaseOperation::StorePipelineStateDesc1 { groups, pipeline } => {
            view.kind = "store-pipeline-groups".to_owned();
            view.groups = Some(groups_view(groups));
            view.pipeline = Some(pipeline_view(pipeline));
        }
        md::StateObjectDatabaseOperation::StoreStateObjectDesc {
            key,
            version,
            state_object,
            parent_key,
        } => {
            view.kind = "store-state-object".to_owned();
            view.key = Some(key_value(key));
            view.version = Some(*version);
            view.parent = parent_key.as_ref().map(|key| key_value(key));
            view.state_object = Some(state_object_view(state_object));
        }
        md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
            groups,
            state_object,
            parent_group_key,
            created_object,
            grow_from_object,
        } => {
            view.kind = "store-state-object-groups".to_owned();
            view.groups = Some(groups_view(groups));
            view.parent_group = parent_group_key.as_ref().map(|key| key_value(key));
            view.created = created_object.map(|object| object.raw());
            view.grow_from = grow_from_object.map(|object| object.raw());
            view.state_object = Some(state_object_view(state_object));
        }
        md::StateObjectDatabaseOperation::BeginTransaction { kind } => {
            view.kind = "begin-transaction".to_owned();
            view.transaction_type = Some(*kind);
        }
        md::StateObjectDatabaseOperation::CommitTransaction => {
            view.kind = "commit-transaction".to_owned();
        }
        md::StateObjectDatabaseOperation::RollbackTransaction => {
            view.kind = "rollback-transaction".to_owned();
        }
        md::StateObjectDatabaseOperation::Checkpoint {
            mode,
            journal_mode,
            previous_journal_mode,
        } => {
            view.kind = "checkpoint".to_owned();
            view.mode = Some(*mode);
            view.journal_mode = Some(*journal_mode);
            view.previous_journal_mode = *previous_journal_mode;
        }
    }
    view
}

pub fn databases_view(capture: &Capture) -> DatabasesView {
    let databases = capture
        .state_object_databases
        .iter()
        .map(|(id, database)| DatabaseView {
            id: id.raw(),
            path: database.path.clone(),
            flags: database.desc.flags,
            journal_mode: database.desc.journal_mode,
            busy_timeout_ms: database.desc.busy_timeout_ms,
            operations: database
                .operations
                .iter()
                .enumerate()
                .map(|(index, operation)| operation_view(index, operation))
                .collect(),
        })
        .collect();
    DatabasesView {
        databases,
        capture: capture
            .state_object_database_capture
            .as_ref()
            .map(|config| DatabaseCaptureView {
                enabled: config.enabled,
                path: config.path.clone(),
            }),
    }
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
