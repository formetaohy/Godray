use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use godray_core::ObjectId;
use godray_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::D3D12_PIPELINE_STATE_STREAM_DESC;
use windows::core::Interface;

use super::{Capture, Error, ReplayState};
use crate::windows::agility;
use crate::windows::translate::{pipeline, state_object};

pub(super) struct ReplayDatabase {
    handle: Option<agility::StateObjectDatabase>,
    path: PathBuf,
}

impl ReplayDatabase {
    fn new(handle: agility::StateObjectDatabase, path: PathBuf) -> Self {
        Self {
            handle: Some(handle),
            path,
        }
    }

    fn handle(&self) -> &agility::StateObjectDatabase {
        self.handle
            .as_ref()
            .expect("replay state object database handle is live")
    }
}

impl Drop for ReplayDatabase {
    fn drop(&mut self) {
        drop(self.handle.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

fn temporary_path(id: ObjectId) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "godray-replay-sodb-{}-{sequence}-{}.sodb",
        std::process::id(),
        id.raw()
    ))
}

fn pipeline_stream(
    state: &ReplayState,
    desc: &md::PipelineDesc,
) -> Result<pipeline::BuiltStreamPipeline, Error> {
    if !matches!(desc, md::PipelineDesc::Stream(_)) {
        return Err(Error::Windows(
            "Direct3D 12 state object database pipeline descriptor is not a pipeline state stream"
                .to_owned(),
        ));
    }
    let mut resolve_root = |root: ObjectId| -> *mut std::ffi::c_void {
        state
            .roots
            .get(&root)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let mut resolve_session = |session: ObjectId| -> *mut std::ffi::c_void {
        state
            .shader_cache_sessions
            .get(&session)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    pipeline::BuiltStreamPipeline::build(desc, &mut resolve_root, &mut resolve_session)
        .map_err(Error::Windows)
}

fn state_object_desc(
    state: &ReplayState,
    desc: &md::StateObjectDesc,
) -> Result<state_object::BuiltStateObject, Error> {
    let mut resolve_root = |root: ObjectId| -> *mut std::ffi::c_void {
        state
            .roots
            .get(&root)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let mut resolve_collection = |collection: ObjectId| -> *mut std::ffi::c_void {
        state
            .state_objects
            .get(&collection)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let mut resolve_session = |session: ObjectId| -> *mut std::ffi::c_void {
        state
            .shader_cache_sessions
            .get(&session)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    state_object::BuiltStateObject::build(
        desc,
        &mut resolve_root,
        &mut resolve_collection,
        &mut resolve_session,
    )
    .map_err(Error::Windows)
}

fn group_arrays(
    groups: &[md::StateObjectDatabaseGroup],
) -> (Vec<agility::DatabaseGroupKey>, Vec<u32>) {
    let keys = groups
        .iter()
        .map(|group| agility::DatabaseGroupKey {
            key: group.key.as_ptr().cast(),
            key_size: group.key.len() as u32,
        })
        .collect();
    let versions = groups.iter().map(|group| group.version).collect();
    (keys, versions)
}

fn optional_key_pointer(key: Option<&Vec<u8>>) -> (*const std::ffi::c_void, u32) {
    match key {
        Some(key) => (key.as_ptr().cast(), key.len() as u32),
        None => (std::ptr::null(), 0),
    }
}

fn apply_operation(
    database: &agility::StateObjectDatabase,
    state: &ReplayState,
    operation: &md::StateObjectDatabaseOperation,
) -> Result<(), Error> {
    match operation {
        md::StateObjectDatabaseOperation::SetApplicationDesc { application } => {
            let built = agility::BuiltDatabaseApplication::build(application);
            match built.app_id() {
                Some(app_id) => database
                    .set_application_desc1(built.desc(), app_id)
                    .map_err(Error::Windows)?,
                None => database
                    .set_application_desc(built.desc())
                    .map_err(Error::Windows)?,
            }
        }
        md::StateObjectDatabaseOperation::StorePipelineStateDesc {
            key,
            version,
            pipeline,
        } => {
            let built = pipeline_stream(state, pipeline)?;
            database
                .store_pipeline_state_desc(
                    key.as_ptr().cast(),
                    key.len() as u32,
                    *version,
                    &built.desc as *const _,
                )
                .map_err(Error::Windows)?;
        }
        md::StateObjectDatabaseOperation::StorePipelineStateDesc1 { groups, pipeline } => {
            let built = pipeline_stream(state, pipeline)?;
            let (keys, versions) = group_arrays(groups);
            database
                .store_pipeline_state_desc1(
                    if keys.is_empty() {
                        std::ptr::null()
                    } else {
                        keys.as_ptr()
                    },
                    if versions.is_empty() {
                        std::ptr::null()
                    } else {
                        versions.as_ptr()
                    },
                    keys.len() as u32,
                    &built.desc as *const D3D12_PIPELINE_STATE_STREAM_DESC,
                )
                .map_err(Error::Windows)?;
        }
        md::StateObjectDatabaseOperation::StoreStateObjectDesc {
            key,
            version,
            state_object,
            parent_key,
        } => {
            let built = state_object_desc(state, state_object)?;
            let (parent, parent_size) = optional_key_pointer(parent_key.as_ref());
            database
                .store_state_object_desc(
                    key.as_ptr().cast(),
                    key.len() as u32,
                    *version,
                    built.desc(),
                    parent,
                    parent_size,
                )
                .map_err(Error::Windows)?;
        }
        md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
            groups,
            state_object,
            parent_group_key,
            created_object,
            grow_from_object,
        } => {
            let built = state_object_desc(state, state_object)?;
            let (keys, versions) = group_arrays(groups);
            let parent = match parent_group_key {
                Some(key) => agility::DatabaseGroupKey {
                    key: key.as_ptr().cast(),
                    key_size: key.len() as u32,
                },
                None => agility::DatabaseGroupKey {
                    key: std::ptr::null(),
                    key_size: 0,
                },
            };
            let created = match created_object {
                Some(id) => Interface::as_raw(state.state_objects.get(id).ok_or_else(|| {
                    Error::Windows(format!(
                        "Direct3D 12 state object database references missing created state object {}",
                        id.raw()
                    ))
                })?),
                None => std::ptr::null_mut(),
            };
            let grow = match grow_from_object {
                Some(id) => Interface::as_raw(state.state_objects.get(id).ok_or_else(|| {
                    Error::Windows(format!(
                        "Direct3D 12 state object database references missing grow state object {}",
                        id.raw()
                    ))
                })?),
                None => std::ptr::null_mut(),
            };
            database
                .store_state_object_desc1(
                    if keys.is_empty() {
                        std::ptr::null()
                    } else {
                        keys.as_ptr()
                    },
                    if versions.is_empty() {
                        std::ptr::null()
                    } else {
                        versions.as_ptr()
                    },
                    keys.len() as u32,
                    built.desc(),
                    if parent_group_key.is_some() {
                        &parent
                    } else {
                        std::ptr::null()
                    },
                    created,
                    grow,
                )
                .map_err(Error::Windows)?;
        }
        md::StateObjectDatabaseOperation::BeginTransaction { kind } => {
            database.begin_transaction(*kind).map_err(Error::Windows)?
        }
        md::StateObjectDatabaseOperation::CommitTransaction => {
            database.commit_transaction().map_err(Error::Windows)?
        }
        md::StateObjectDatabaseOperation::RollbackTransaction => {
            database.rollback_transaction().map_err(Error::Windows)?
        }
        md::StateObjectDatabaseOperation::Checkpoint {
            mode, journal_mode, ..
        } => {
            let _ = database
                .checkpoint(*mode, *journal_mode)
                .map_err(Error::Windows)?;
        }
    }
    Ok(())
}

pub(super) fn create(state: &mut ReplayState, capture: &Capture) -> Result<(), Error> {
    if capture.state_object_databases.is_empty() {
        return Ok(());
    }
    let factory = agility::StateObjectDatabaseFactory::open().map_err(Error::Windows)?;
    let mut databases = BTreeMap::new();
    for (&id, database) in &capture.state_object_databases {
        let path = temporary_path(id);
        let _ = std::fs::remove_file(&path);
        let path_text = path.to_string_lossy().into_owned();
        let handle = if let (Some(journal_mode), Some(busy_timeout_ms)) =
            (database.desc.journal_mode, database.desc.busy_timeout_ms)
        {
            factory
                .create_database1(
                    &path_text,
                    &agility::StateObjectDatabaseDesc {
                        flags: database.desc.flags as i32,
                        journal_mode: journal_mode as i32,
                        busy_timeout_ms,
                    },
                )
                .map_err(Error::Windows)?
        } else {
            factory
                .create_database(&path_text, database.desc.flags)
                .map_err(Error::Windows)?
        };
        let stored = ReplayDatabase::new(handle, path);
        for operation in &database.operations {
            apply_operation(stored.handle(), state, operation)?;
        }
        databases.insert(id, stored);
    }
    state.state_object_databases = databases;
    Ok(())
}
