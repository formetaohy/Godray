use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeInfo {
    pub sdk_version: u32,
    pub library_path: String,
}

impl RuntimeInfo {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.sdk_version);
        writer.string(&self.library_path)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sdk_version: reader.u32()?,
            library_path: reader.string()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplicationIdentity {
    pub executable: String,
    pub name: String,
    pub version: u64,
    pub engine: String,
    pub engine_version: u64,
    pub app_id: [u8; 16],
}

impl ApplicationIdentity {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.executable)?;
        writer.string(&self.name)?;
        writer.u64(self.version);
        writer.string(&self.engine)?;
        writer.u64(self.engine_version);
        for byte in self.app_id {
            writer.u8(byte);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let executable = reader.string()?;
        let name = reader.string()?;
        let version = reader.u64()?;
        let engine = reader.string()?;
        let engine_version = reader.u64()?;
        let mut app_id = [0u8; 16];
        for byte in &mut app_id {
            *byte = reader.u8()?;
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PsdbBinding {
    pub session: ObjectId,
    pub flags: u32,
}

impl PsdbBinding {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.u32(self.session.raw());
        writer.u32(self.flags);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            session: ObjectId::from_raw(reader.u32()?),
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderCacheFileDesc {
    pub types: u32,
    pub maximum_size_bytes: u64,
    pub path: String,
}

impl ShaderCacheFileDesc {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.types);
        writer.u64(self.maximum_size_bytes);
        writer.string(&self.path)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            types: reader.u32()?,
            maximum_size_bytes: reader.u64()?,
            path: reader.string()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderCacheSessionDesc {
    Memory {
        identifier: [u8; 16],
        flags: u32,
        maximum_in_memory_cache_size_bytes: u32,
        maximum_in_memory_cache_entries: u32,
        version: u64,
    },
    Disk {
        identifier: [u8; 16],
        flags: u32,
        directory: String,
        maximum_in_memory_cache_size_bytes: u32,
        maximum_in_memory_cache_entries: u32,
        maximum_value_file_size_bytes: u64,
        version: u64,
    },
    File {
        files: Vec<ShaderCacheFileDesc>,
        flags: u32,
    },
    Registered {
        component_name: String,
        flags: u32,
    },
}

impl ShaderCacheSessionDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Memory {
                identifier,
                flags,
                maximum_in_memory_cache_size_bytes,
                maximum_in_memory_cache_entries,
                version,
            } => {
                writer.u8(0);
                put_identifier(writer, *identifier);
                writer.u32(*flags);
                writer.u32(*maximum_in_memory_cache_size_bytes);
                writer.u32(*maximum_in_memory_cache_entries);
                writer.u64(*version);
            }
            Self::Disk {
                identifier,
                flags,
                directory,
                maximum_in_memory_cache_size_bytes,
                maximum_in_memory_cache_entries,
                maximum_value_file_size_bytes,
                version,
            } => {
                writer.u8(1);
                put_identifier(writer, *identifier);
                writer.u32(*flags);
                writer.string(directory)?;
                writer.u32(*maximum_in_memory_cache_size_bytes);
                writer.u32(*maximum_in_memory_cache_entries);
                writer.u64(*maximum_value_file_size_bytes);
                writer.u64(*version);
            }
            Self::File { files, flags } => {
                writer.u8(2);
                writer.count(files.len())?;
                for file in files {
                    file.encode(writer)?;
                }
                writer.u32(*flags);
            }
            Self::Registered {
                component_name,
                flags,
            } => {
                writer.u8(3);
                writer.string(component_name)?;
                writer.u32(*flags);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Memory {
                identifier: get_identifier(reader)?,
                flags: reader.u32()?,
                maximum_in_memory_cache_size_bytes: reader.u32()?,
                maximum_in_memory_cache_entries: reader.u32()?,
                version: reader.u64()?,
            }),
            1 => Ok(Self::Disk {
                identifier: get_identifier(reader)?,
                flags: reader.u32()?,
                directory: reader.string()?,
                maximum_in_memory_cache_size_bytes: reader.u32()?,
                maximum_in_memory_cache_entries: reader.u32()?,
                maximum_value_file_size_bytes: reader.u64()?,
                version: reader.u64()?,
            }),
            2 => {
                let count = reader.count()?;
                let mut files = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    files.push(ShaderCacheFileDesc::decode(reader)?);
                }
                Ok(Self::File {
                    files,
                    flags: reader.u32()?,
                })
            }
            3 => Ok(Self::Registered {
                component_name: reader.string()?,
                flags: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d shader cache session mode",
                value: u32::from(value),
            }),
        }
    }
}

fn put_identifier(writer: &mut Writer, identifier: [u8; 16]) {
    for byte in identifier {
        writer.u8(byte);
    }
}

fn get_identifier(reader: &mut Reader<'_>) -> Result<[u8; 16]> {
    let mut identifier = [0u8; 16];
    for byte in &mut identifier {
        *byte = reader.u8()?;
    }
    Ok(identifier)
}
