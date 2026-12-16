use super::*;
use crate::windows::agility;
use crate::windows::translate::{pipeline, state_object};
use windows::core::PCWSTR;

fn parse_or_abort<T>(value: Result<T, String>) -> T {
    match value {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    }
}

unsafe fn wide_string(pointer: PCWSTR, what: &str) -> Result<String, String> {
    if pointer.0.is_null() {
        return Err(format!("Direct3D 12 {what} has a null string"));
    }
    let mut length = 0usize;
    unsafe {
        while *pointer.0.add(length) != 0 {
            length += 1;
        }
    }
    String::from_utf16(unsafe { std::slice::from_raw_parts(pointer.0, length) })
        .map_err(|_| format!("Direct3D 12 {what} is not valid UTF-16"))
}

unsafe fn optional_wide_string(pointer: PCWSTR, what: &str) -> Result<Option<String>, String> {
    if pointer.0.is_null() {
        Ok(None)
    } else {
        Ok(Some(unsafe { wide_string(pointer, what) }?))
    }
}

fn read_key(pointer: *const c_void, size: u32, what: &str) -> Result<Vec<u8>, String> {
    if size == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!("Direct3D 12 {what} key pointer is null"));
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size as usize) }.to_vec())
}

fn read_optional_key(
    pointer: *const c_void,
    size: u32,
    what: &str,
) -> Result<Option<Vec<u8>>, String> {
    if pointer.is_null() {
        if size != 0 {
            return Err(format!(
                "Direct3D 12 {what} has a null key pointer with size {size}"
            ));
        }
        return Ok(None);
    }
    Ok(Some(read_key(pointer, size, what)?))
}

fn read_groups(
    keys: *const agility::DatabaseGroupKey,
    versions: *const u32,
    count: u32,
    what: &str,
) -> Result<Vec<md::StateObjectDatabaseGroup>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if keys.is_null() {
        return Err(format!("Direct3D 12 {what} group keys are null"));
    }
    if versions.is_null() {
        return Err(format!("Direct3D 12 {what} group versions are null"));
    }
    let keys = unsafe { std::slice::from_raw_parts(keys, count as usize) };
    let versions = unsafe { std::slice::from_raw_parts(versions, count as usize) };
    let mut groups = Vec::with_capacity(keys.len());
    for (key, version) in keys.iter().zip(versions.iter()) {
        groups.push(md::StateObjectDatabaseGroup {
            key: read_key(key.key, key.key_size, what)?,
            version: *version,
        });
    }
    Ok(groups)
}

fn read_optional_group_key(
    key: *const agility::DatabaseGroupKey,
    what: &str,
) -> Result<Option<Vec<u8>>, String> {
    if key.is_null() {
        return Ok(None);
    }
    let key = unsafe { &*key };
    Ok(Some(read_key(key.key, key.key_size, what)?))
}

fn read_optional_state_object(
    pointer: *mut c_void,
    what: &str,
) -> Result<Option<ObjectId>, String> {
    if pointer.is_null() {
        return Ok(None);
    }
    let entry = wrapper_registry().get(&(pointer as usize)).copied();
    match entry {
        Some((_, Kind::StateObject, id)) if id != 0 => Ok(Some(ObjectId::from_raw(id))),
        _ => Err(format!(
            "Direct3D 12 {what} referenced an untracked state object"
        )),
    }
}

fn parse_stream_pipeline(
    desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
) -> Result<md::PipelineDesc, String> {
    if desc.is_null() {
        return Err(
            "Direct3D 12 state object database pipeline state stream descriptor is null".to_owned(),
        );
    }
    let mut resolve_root = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
        let (id, _) = unsafe { resolve_root_signature(pointer) };
        Ok(id)
    };
    let mut resolve_session = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
        unsafe { resolve_shader_cache_session(pointer).map(|(id, _)| id) }
    };
    pipeline::stream_from_windows(unsafe { &*desc }, &mut resolve_root, &mut resolve_session)
}

fn parse_state_object(desc: *const D3D12_STATE_OBJECT_DESC) -> Result<md::StateObjectDesc, String> {
    if desc.is_null() {
        return Err("Direct3D 12 state object database state object descriptor is null".to_owned());
    }
    let mut resolve_root = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
        let (id, _) = unsafe { resolve_root_signature(pointer) };
        Ok(id)
    };
    let mut resolve_collection = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
        let (id, _) = unsafe { resolve_state_object(pointer) };
        Ok(id)
    };
    let mut resolve_session = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
        unsafe { resolve_shader_cache_session(pointer).map(|(id, _)| id) }
    };
    state_object::from_windows(
        unsafe { &*desc },
        &mut resolve_root,
        &mut resolve_collection,
        &mut resolve_session,
    )
}

fn record_operation(database: u32, operation: md::StateObjectDatabaseOperation) {
    if database == 0 {
        return;
    }
    let mut guard = state();
    if guard.finished {
        return;
    }
    guard
        .records
        .push(md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(database),
            operation,
        });
}

fn database_table(extended: bool) -> Vec<usize> {
    let slots = if extended { 26 } else { 10 };
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[3] = database_set_application_desc as *const () as usize;
    table[5] = database_store_pipeline_state_desc as *const () as usize;
    table[7] = database_store_state_object_desc as *const () as usize;
    if extended {
        table[13] = database_set_application_desc1 as *const () as usize;
        table[19] = database_begin_transaction as *const () as usize;
        table[20] = database_commit_transaction as *const () as usize;
        table[21] = database_rollback_transaction as *const () as usize;
        table[23] = database_checkpoint as *const () as usize;
        table[24] = database_store_pipeline_state_desc1 as *const () as usize;
        table[25] = database_store_state_object_desc1 as *const () as usize;
    }
    set_common(&mut table);
    table
}

fn factory_table(extended: bool) -> Vec<usize> {
    let slots = if extended { 5 } else { 4 };
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[3] = factory_create_database as *const () as usize;
    if extended {
        table[4] = factory_create_database1 as *const () as usize;
    }
    set_common(&mut table);
    table
}

fn capture_table() -> Vec<usize> {
    let mut table = (0..4).map(forwarder).collect::<Vec<_>>();
    table[3] = database_capture_enable as *const () as usize;
    set_common(&mut table);
    table
}

pub(super) unsafe fn wrap_factory(raw: *mut c_void) -> *mut c_void {
    let extended =
        unsafe { raw_query_interface(raw, &agility::IID_STATE_OBJECT_DATABASE_FACTORY1) };
    let table = factory_table(extended);
    unsafe { wrap_object(raw, Kind::StateObjectDatabaseFactory, 0, table) }
}

unsafe fn wrap_state_object_database(raw: *mut c_void, id: u32) -> *mut c_void {
    let extended = unsafe { raw_query_interface(raw, &agility::IID_STATE_OBJECT_DATABASE1) };
    let table = database_table(extended);
    unsafe { wrap_object(raw, Kind::StateObjectDatabase, id, table) }
}

pub(super) unsafe fn wrap_capture(raw: *mut c_void) -> *mut c_void {
    let table = capture_table();
    unsafe { wrap_object(raw, Kind::StateObjectDatabaseCapture, 0, table) }
}

fn record_database_creation(path: String, desc: md::StateObjectDatabaseDesc) -> u32 {
    let mut guard = state();
    if guard.finished {
        return 0;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::StateObjectDatabase {
        id: ObjectId::from_raw(id),
        path,
        desc,
    });
    id
}

unsafe fn finish_database_creation(
    raw: *mut c_void,
    path: String,
    desc: md::StateObjectDatabaseDesc,
    output: *mut *mut c_void,
) {
    let id = record_database_creation(path, desc);
    let wrapped = unsafe { wrap_state_object_database(raw, id) };
    unsafe { *output = wrapped };
}

unsafe extern "system" fn factory_create_database(
    this: *mut c_void,
    database_file: PCWSTR,
    flags: i32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        i32,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(3)) };
    let result = unsafe { call(wrapper.inner, database_file, flags, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if state().finished {
        let wrapped = unsafe { wrap_state_object_database(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let path = parse_or_abort(unsafe { wide_string(database_file, "state object database path") });
    let desc = md::StateObjectDatabaseDesc {
        flags: flags as u32,
        journal_mode: None,
        busy_timeout_ms: None,
    };
    unsafe { finish_database_creation(raw, path, desc, output) };
    result
}

unsafe extern "system" fn factory_create_database1(
    this: *mut c_void,
    database_file: PCWSTR,
    desc: *const agility::StateObjectDatabaseDesc,
    info_queue: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        *const agility::StateObjectDatabaseDesc,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(4)) };
    let result = unsafe { call(wrapper.inner, database_file, desc, info_queue, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if state().finished {
        let wrapped = unsafe { wrap_state_object_database(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let path = parse_or_abort(unsafe { wide_string(database_file, "state object database path") });
    let desc = parse_or_abort(unsafe { agility::state_object_database_desc_from_windows(desc) });
    unsafe { finish_database_creation(raw, path, desc, output) };
    result
}

unsafe extern "system" fn database_set_application_desc(
    this: *mut c_void,
    desc: *const agility::ApplicationDesc,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(*mut c_void, *const agility::ApplicationDesc) -> HRESULT =
        unsafe { std::mem::transmute(*original.add(3)) };
    let result = unsafe { call(wrapper.inner, desc) };
    if result.0 >= 0 && !state().finished {
        let application = parse_or_abort(unsafe {
            agility::database_application_from_windows(desc, std::ptr::null())
        });
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::SetApplicationDesc { application },
        );
    }
    result
}

unsafe extern "system" fn database_store_pipeline_state_desc(
    this: *mut c_void,
    key: *const c_void,
    key_size: u32,
    version: u32,
    desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        u32,
        u32,
        *const D3D12_PIPELINE_STATE_STREAM_DESC,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(5)) };
    let result = unsafe { call(wrapper.inner, key, key_size, version, desc) };
    if result.0 >= 0 && !state().finished {
        let key = parse_or_abort(read_key(key, key_size, "pipeline state desc"));
        let pipeline = parse_or_abort(parse_stream_pipeline(desc));
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::StorePipelineStateDesc {
                key,
                version,
                pipeline,
            },
        );
    }
    result
}

unsafe extern "system" fn database_store_state_object_desc(
    this: *mut c_void,
    key: *const c_void,
    key_size: u32,
    version: u32,
    desc: *const D3D12_STATE_OBJECT_DESC,
    parent_key: *const c_void,
    parent_key_size: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        u32,
        u32,
        *const D3D12_STATE_OBJECT_DESC,
        *const c_void,
        u32,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(7)) };
    let result = unsafe {
        call(
            wrapper.inner,
            key,
            key_size,
            version,
            desc,
            parent_key,
            parent_key_size,
        )
    };
    if result.0 >= 0 && !state().finished {
        let key = parse_or_abort(read_key(key, key_size, "state object desc"));
        let parent_key = parse_or_abort(read_optional_key(
            parent_key,
            parent_key_size,
            "state object desc parent",
        ));
        let state_object = parse_or_abort(parse_state_object(desc));
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::StoreStateObjectDesc {
                key,
                version,
                state_object,
                parent_key,
            },
        );
    }
    result
}

unsafe extern "system" fn database_set_application_desc1(
    this: *mut c_void,
    desc: *const agility::ApplicationDesc,
    app_id: *const GUID,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const agility::ApplicationDesc,
        *const GUID,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(13)) };
    let result = unsafe { call(wrapper.inner, desc, app_id) };
    if result.0 >= 0 && !state().finished {
        let application =
            parse_or_abort(unsafe { agility::database_application_from_windows(desc, app_id) });
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::SetApplicationDesc { application },
        );
    }
    result
}

unsafe extern "system" fn database_begin_transaction(this: *mut c_void, kind: i32) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT =
        unsafe { std::mem::transmute(*original.add(19)) };
    let result = unsafe { call(wrapper.inner, kind) };
    if result.0 >= 0 && !state().finished {
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::BeginTransaction { kind: kind as u32 },
        );
    }
    result
}

unsafe extern "system" fn database_commit_transaction(this: *mut c_void) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(*mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(*original.add(20)) };
    let result = unsafe { call(wrapper.inner) };
    if result.0 >= 0 && !state().finished {
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::CommitTransaction,
        );
    }
    result
}

unsafe extern "system" fn database_rollback_transaction(this: *mut c_void) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(*mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(*original.add(21)) };
    let result = unsafe { call(wrapper.inner) };
    if result.0 >= 0 && !state().finished {
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::RollbackTransaction,
        );
    }
    result
}

unsafe extern "system" fn database_checkpoint(
    this: *mut c_void,
    mode: i32,
    journal_mode: i32,
    previous_journal_mode: *mut i32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(*mut c_void, i32, i32, *mut i32) -> HRESULT =
        unsafe { std::mem::transmute(*original.add(23)) };
    let result = unsafe { call(wrapper.inner, mode, journal_mode, previous_journal_mode) };
    if result.0 >= 0 && !state().finished {
        let previous = if previous_journal_mode.is_null() {
            None
        } else {
            Some(unsafe { *previous_journal_mode } as u32)
        };
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::Checkpoint {
                mode: mode as u32,
                journal_mode: journal_mode as u32,
                previous_journal_mode: previous,
            },
        );
    }
    result
}

unsafe extern "system" fn database_store_pipeline_state_desc1(
    this: *mut c_void,
    group_keys: *const agility::DatabaseGroupKey,
    versions: *const u32,
    num_group_keys: u32,
    desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const agility::DatabaseGroupKey,
        *const u32,
        u32,
        *const D3D12_PIPELINE_STATE_STREAM_DESC,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(24)) };
    let result = unsafe { call(wrapper.inner, group_keys, versions, num_group_keys, desc) };
    if result.0 >= 0 && !state().finished {
        let groups = parse_or_abort(read_groups(
            group_keys,
            versions,
            num_group_keys,
            "pipeline state desc",
        ));
        let pipeline = parse_or_abort(parse_stream_pipeline(desc));
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::StorePipelineStateDesc1 { groups, pipeline },
        );
    }
    result
}

unsafe extern "system" fn database_store_state_object_desc1(
    this: *mut c_void,
    group_keys: *const agility::DatabaseGroupKey,
    versions: *const u32,
    num_group_keys: u32,
    desc: *const D3D12_STATE_OBJECT_DESC,
    parent_group_key: *const agility::DatabaseGroupKey,
    created_object: *mut c_void,
    grow_from_object: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const agility::DatabaseGroupKey,
        *const u32,
        u32,
        *const D3D12_STATE_OBJECT_DESC,
        *const agility::DatabaseGroupKey,
        *mut c_void,
        *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(25)) };
    let result = unsafe {
        call(
            wrapper.inner,
            group_keys,
            versions,
            num_group_keys,
            desc,
            parent_group_key,
            created_object,
            grow_from_object,
        )
    };
    if result.0 >= 0 && !state().finished {
        let groups = parse_or_abort(read_groups(
            group_keys,
            versions,
            num_group_keys,
            "state object desc",
        ));
        let state_object = parse_or_abort(parse_state_object(desc));
        let parent_group_key = parse_or_abort(read_optional_group_key(
            parent_group_key,
            "state object desc parent group",
        ));
        let created_object = parse_or_abort(read_optional_state_object(
            created_object,
            "state object desc created object",
        ));
        let grow_from_object = parse_or_abort(read_optional_state_object(
            grow_from_object,
            "state object desc grow from object",
        ));
        record_operation(
            wrapper.object_id,
            md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
                groups,
                state_object,
                parent_group_key,
                created_object,
                grow_from_object,
            },
        );
    }
    result
}

unsafe extern "system" fn database_capture_enable(
    this: *mut c_void,
    enable: windows::core::BOOL,
    database_file: PCWSTR,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let call: unsafe extern "system" fn(*mut c_void, windows::core::BOOL, PCWSTR) =
        unsafe { std::mem::transmute(*original.add(3)) };
    unsafe { call(wrapper.inner, enable, database_file) };
    let mut guard = state();
    if guard.finished {
        return;
    }
    let path = parse_or_abort(unsafe {
        optional_wide_string(database_file, "state object database capture path")
    });
    guard.records.push(md::Record::StateObjectDatabaseCapture(
        md::StateObjectDatabaseCapture {
            enabled: enable.as_bool(),
            path,
        },
    ));
}
