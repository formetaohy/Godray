use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabaseGroupView {
    pub key: String,
    pub version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabaseApplicationView {
    pub executable: String,
    pub name: String,
    pub version: u64,
    pub engine: String,
    pub engine_version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabasePipelineView {
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabaseStateObjectView {
    pub object_type: u32,
    pub roots: usize,
    pub subobjects: usize,
    pub libraries: usize,
    pub exports: usize,
    pub hit_groups: usize,
    pub work_graphs: usize,
    pub programs: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabaseOperationView {
    pub index: usize,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application: Option<DatabaseApplicationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<DatabaseGroupView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<DatabasePipelineView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_object: Option<DatabaseStateObjectView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grow_from: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transaction_type: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal_mode: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_journal_mode: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabaseView {
    pub id: u32,
    pub path: String,
    pub flags: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal_mode: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy_timeout_ms: Option<u32>,
    pub operations: Vec<DatabaseOperationView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabaseCaptureView {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DatabasesView {
    pub databases: Vec<DatabaseView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<DatabaseCaptureView>,
}
