use godray_core::binary::{Reader, Writer};

use crate::codec::{get_bytes, get_vec, put_bytes, put_vec};
use crate::error::Result;

pub const STRUCTURE_TYPE_PIPELINE_BINARY_FEATURES_KHR: i32 = 1_000_483_000;
pub const STRUCTURE_TYPE_PIPELINE_BINARY_CREATE_INFO_KHR: i32 = 1_000_483_001;
pub const STRUCTURE_TYPE_PIPELINE_BINARY_INFO_KHR: i32 = 1_000_483_002;
pub const STRUCTURE_TYPE_PIPELINE_BINARY_KEY_KHR: i32 = 1_000_483_003;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_PIPELINE_BINARY_PROPERTIES_KHR: i32 = 1_000_483_004;
pub const STRUCTURE_TYPE_RELEASE_CAPTURED_PIPELINE_DATA_INFO_KHR: i32 = 1_000_483_005;
pub const STRUCTURE_TYPE_PIPELINE_BINARY_DATA_INFO_KHR: i32 = 1_000_483_006;
pub const STRUCTURE_TYPE_PIPELINE_CREATE_INFO_KHR: i32 = 1_000_483_007;
pub const STRUCTURE_TYPE_DEVICE_PIPELINE_BINARY_INTERNAL_CACHE_CONTROL_KHR: i32 = 1_000_483_008;
pub const STRUCTURE_TYPE_PIPELINE_BINARY_HANDLES_INFO_KHR: i32 = 1_000_483_009;

pub const MAX_PIPELINE_BINARY_KEY_SIZE_KHR: usize = 32;
pub const PIPELINE_BINARY_MISSING_KHR: i32 = 1_000_483_000;
pub const ERROR_NOT_ENOUGH_SPACE_KHR: i32 = -1_000_483_000;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineBinaryCreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub p_keys_and_data_info: *const PipelineBinaryKeysAndDataKhr,
    pub pipeline: u64,
    pub p_pipeline_create_info: *const PipelineCreateInfoKhr,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineBinaryHandlesInfoKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub pipeline_binary_count: u32,
    pub p_pipeline_binaries: *mut u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineBinaryDataKhr {
    pub data_size: usize,
    pub p_data: *mut std::ffi::c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineBinaryKeysAndDataKhr {
    pub binary_count: u32,
    pub p_pipeline_binary_keys: *const PipelineBinaryKeyKhr,
    pub p_pipeline_binary_data: *const PipelineBinaryDataKhr,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineBinaryKeyKhr {
    pub s_type: i32,
    pub p_next: *mut std::ffi::c_void,
    pub key_size: u32,
    pub key: [u8; MAX_PIPELINE_BINARY_KEY_SIZE_KHR],
}

impl Default for PipelineBinaryKeyKhr {
    fn default() -> Self {
        Self {
            s_type: STRUCTURE_TYPE_PIPELINE_BINARY_KEY_KHR,
            p_next: std::ptr::null_mut(),
            key_size: 0,
            key: [0; MAX_PIPELINE_BINARY_KEY_SIZE_KHR],
        }
    }
}

impl PipelineBinaryKeyKhr {
    pub fn bytes(&self) -> &[u8] {
        let length = usize::try_from(self.key_size)
            .unwrap_or(usize::MAX)
            .min(MAX_PIPELINE_BINARY_KEY_SIZE_KHR);
        &self.key[..length]
    }

    pub fn set_bytes(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() > MAX_PIPELINE_BINARY_KEY_SIZE_KHR {
            return false;
        }
        self.key_size = bytes.len() as u32;
        self.key[..bytes.len()].copy_from_slice(bytes);
        self.key[bytes.len()..].fill(0);
        true
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineBinaryInfoKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub binary_count: u32,
    pub p_pipeline_binaries: *const u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineBinaryDataInfoKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub pipeline_binary: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ReleaseCapturedPipelineDataInfoKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub pipeline: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PipelineCreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DevicePipelineBinaryInternalCacheControlKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub disable_internal_cache: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDevicePipelineBinaryPropertiesKhr {
    pub s_type: i32,
    pub p_next: *mut std::ffi::c_void,
    pub pipeline_binary_internal_cache: u32,
    pub pipeline_binary_internal_cache_control: u32,
    pub pipeline_binary_prefers_internal_cache: u32,
    pub pipeline_binary_precompiled_internal_cache: u32,
    pub pipeline_binary_compressed_data: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineBinaryProperties {
    pub internal_cache: bool,
    pub internal_cache_control: bool,
    pub prefers_internal_cache: bool,
    pub precompiled_internal_cache: bool,
    pub compressed_data: bool,
}

impl PipelineBinaryProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.bool(self.internal_cache);
        writer.bool(self.internal_cache_control);
        writer.bool(self.prefers_internal_cache);
        writer.bool(self.precompiled_internal_cache);
        writer.bool(self.compressed_data);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            internal_cache: reader.bool()?,
            internal_cache_control: reader.bool()?,
            prefers_internal_cache: reader.bool()?,
            precompiled_internal_cache: reader.bool()?,
            compressed_data: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineBinary {
    pub key: Vec<u8>,
    pub data: Vec<u8>,
}

impl PipelineBinary {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        if self.key.len() > MAX_PIPELINE_BINARY_KEY_SIZE_KHR {
            return Err(crate::Error::OutOfRange {
                kind: "pipeline binary key bytes",
                value: self.key.len() as u64,
                limit: MAX_PIPELINE_BINARY_KEY_SIZE_KHR as u64,
            });
        }
        put_bytes(writer, &self.key)?;
        put_bytes(writer, &self.data)
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let key = get_bytes(reader)?;
        if key.len() > MAX_PIPELINE_BINARY_KEY_SIZE_KHR {
            return Err(crate::Error::OutOfRange {
                kind: "pipeline binary key bytes",
                value: key.len() as u64,
                limit: MAX_PIPELINE_BINARY_KEY_SIZE_KHR as u64,
            });
        }
        Ok(Self {
            key,
            data: get_bytes(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineBinarySet {
    pub pipeline: Option<u64>,
    pub binaries: Vec<PipelineBinary>,
}

impl PipelineBinarySet {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self.pipeline {
            Some(pipeline) => {
                writer.bool(true);
                writer.u64(pipeline);
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.binaries, |writer, binary| {
            binary.encode(writer)
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            pipeline: if reader.bool()? {
                Some(reader.u64()?)
            } else {
                None
            },
            binaries: get_vec(reader, PipelineBinary::decode)?,
        })
    }
}
