use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use super::pipeline::PipelineDesc;
use super::state_object::StateObjectDesc;
use super::{get_option_object, put_option_object};
use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateObjectDatabaseDesc {
    pub flags: u32,
    pub journal_mode: Option<u32>,
    pub busy_timeout_ms: Option<u32>,
}

impl StateObjectDatabaseDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.flags);
        put_optional_u32(writer, self.journal_mode);
        put_optional_u32(writer, self.busy_timeout_ms);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            journal_mode: get_optional_u32(reader)?,
            busy_timeout_ms: get_optional_u32(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateObjectDatabaseCapture {
    pub enabled: bool,
    pub path: Option<String>,
}

impl StateObjectDatabaseCapture {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.bool(self.enabled);
        put_optional_string(writer, self.path.as_deref())?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            enabled: reader.bool()?,
            path: get_optional_string(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateObjectDatabaseApplication {
    pub executable: String,
    pub name: String,
    pub version: u64,
    pub engine: String,
    pub engine_version: u64,
    pub app_id: Option<[u8; 16]>,
}

impl StateObjectDatabaseApplication {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.executable)?;
        writer.string(&self.name)?;
        writer.u64(self.version);
        writer.string(&self.engine)?;
        writer.u64(self.engine_version);
        match self.app_id {
            Some(app_id) => {
                writer.bool(true);
                for byte in app_id {
                    writer.u8(byte);
                }
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let executable = reader.string()?;
        let name = reader.string()?;
        let version = reader.u64()?;
        let engine = reader.string()?;
        let engine_version = reader.u64()?;
        let app_id = if reader.bool()? {
            let mut app_id = [0u8; 16];
            for byte in &mut app_id {
                *byte = reader.u8()?;
            }
            Some(app_id)
        } else {
            None
        };
        Ok(Self {
            executable,
            name,
            version,
            engine,
            engine_version,
            app_id,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateObjectDatabaseGroup {
    pub key: Vec<u8>,
    pub version: u32,
}

impl StateObjectDatabaseGroup {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_key(writer, &self.key)?;
        writer.u32(self.version);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            key: get_key(reader)?,
            version: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateObjectDatabaseOperation {
    SetApplicationDesc {
        application: StateObjectDatabaseApplication,
    },
    StorePipelineStateDesc {
        key: Vec<u8>,
        version: u32,
        pipeline: PipelineDesc,
    },
    StorePipelineStateDesc1 {
        groups: Vec<StateObjectDatabaseGroup>,
        pipeline: PipelineDesc,
    },
    StoreStateObjectDesc {
        key: Vec<u8>,
        version: u32,
        state_object: StateObjectDesc,
        parent_key: Option<Vec<u8>>,
    },
    StoreStateObjectDesc1 {
        groups: Vec<StateObjectDatabaseGroup>,
        state_object: StateObjectDesc,
        parent_group_key: Option<Vec<u8>>,
        created_object: Option<ObjectId>,
        grow_from_object: Option<ObjectId>,
    },
    BeginTransaction {
        kind: u32,
    },
    CommitTransaction,
    RollbackTransaction,
    Checkpoint {
        mode: u32,
        journal_mode: u32,
        previous_journal_mode: Option<u32>,
    },
}

impl StateObjectDatabaseOperation {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::SetApplicationDesc { application } => {
                writer.u8(0);
                application.encode(writer)?;
            }
            Self::StorePipelineStateDesc {
                key,
                version,
                pipeline,
            } => {
                writer.u8(1);
                put_key(writer, key)?;
                writer.u32(*version);
                pipeline.encode(writer)?;
            }
            Self::StorePipelineStateDesc1 { groups, pipeline } => {
                writer.u8(2);
                put_groups(writer, groups)?;
                pipeline.encode(writer)?;
            }
            Self::StoreStateObjectDesc {
                key,
                version,
                state_object,
                parent_key,
            } => {
                writer.u8(3);
                put_key(writer, key)?;
                writer.u32(*version);
                state_object.encode(writer)?;
                put_optional_key(writer, parent_key.as_deref())?;
            }
            Self::StoreStateObjectDesc1 {
                groups,
                state_object,
                parent_group_key,
                created_object,
                grow_from_object,
            } => {
                writer.u8(4);
                put_groups(writer, groups)?;
                state_object.encode(writer)?;
                put_optional_key(writer, parent_group_key.as_deref())?;
                put_option_object(writer, *created_object);
                put_option_object(writer, *grow_from_object);
            }
            Self::BeginTransaction { kind } => {
                writer.u8(5);
                writer.u32(*kind);
            }
            Self::CommitTransaction => writer.u8(6),
            Self::RollbackTransaction => writer.u8(7),
            Self::Checkpoint {
                mode,
                journal_mode,
                previous_journal_mode,
            } => {
                writer.u8(8);
                writer.u32(*mode);
                writer.u32(*journal_mode);
                put_optional_u32(writer, *previous_journal_mode);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::SetApplicationDesc {
                application: StateObjectDatabaseApplication::decode(reader)?,
            }),
            1 => Ok(Self::StorePipelineStateDesc {
                key: get_key(reader)?,
                version: reader.u32()?,
                pipeline: PipelineDesc::decode(reader)?,
            }),
            2 => Ok(Self::StorePipelineStateDesc1 {
                groups: get_groups(reader)?,
                pipeline: PipelineDesc::decode(reader)?,
            }),
            3 => Ok(Self::StoreStateObjectDesc {
                key: get_key(reader)?,
                version: reader.u32()?,
                state_object: StateObjectDesc::decode(reader)?,
                parent_key: get_optional_key(reader)?,
            }),
            4 => Ok(Self::StoreStateObjectDesc1 {
                groups: get_groups(reader)?,
                state_object: StateObjectDesc::decode(reader)?,
                parent_group_key: get_optional_key(reader)?,
                created_object: get_option_object(reader)?,
                grow_from_object: get_option_object(reader)?,
            }),
            5 => Ok(Self::BeginTransaction {
                kind: reader.u32()?,
            }),
            6 => Ok(Self::CommitTransaction),
            7 => Ok(Self::RollbackTransaction),
            8 => Ok(Self::Checkpoint {
                mode: reader.u32()?,
                journal_mode: reader.u32()?,
                previous_journal_mode: get_optional_u32(reader)?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d state object database operation",
                value: u32::from(value),
            }),
        }
    }
}

fn put_key(writer: &mut Writer, key: &[u8]) -> Result<()> {
    writer.count(key.len())?;
    writer.bytes(key);
    Ok(())
}

fn get_key(reader: &mut Reader<'_>) -> Result<Vec<u8>> {
    Ok(reader.bytes()?)
}

fn put_optional_key(writer: &mut Writer, key: Option<&[u8]>) -> Result<()> {
    match key {
        Some(key) => {
            writer.bool(true);
            put_key(writer, key)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_optional_key(reader: &mut Reader<'_>) -> Result<Option<Vec<u8>>> {
    Ok(if reader.bool()? {
        Some(get_key(reader)?)
    } else {
        None
    })
}

fn put_optional_u32(writer: &mut Writer, value: Option<u32>) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.u32(value);
        }
        None => writer.bool(false),
    }
}

fn get_optional_u32(reader: &mut Reader<'_>) -> Result<Option<u32>> {
    Ok(if reader.bool()? {
        Some(reader.u32()?)
    } else {
        None
    })
}

fn put_optional_string(writer: &mut Writer, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.string(value)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_optional_string(reader: &mut Reader<'_>) -> Result<Option<String>> {
    Ok(if reader.bool()? {
        Some(reader.string()?)
    } else {
        None
    })
}

fn put_groups(writer: &mut Writer, groups: &[StateObjectDatabaseGroup]) -> Result<()> {
    writer.count(groups.len())?;
    for group in groups {
        group.encode(writer)?;
    }
    Ok(())
}

fn get_groups(reader: &mut Reader<'_>) -> Result<Vec<StateObjectDatabaseGroup>> {
    let count = reader.count()?;
    let mut groups = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        groups.push(StateObjectDatabaseGroup::decode(reader)?);
    }
    Ok(groups)
}
