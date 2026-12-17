use crate::error::{Error, Result};

pub const SHADER_KIND_MESH: u8 = 13;
pub const SHADER_KIND_AMPLIFICATION: u8 = 14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeshPrimitiveTopology {
    Line,
    Triangle,
    Unknown(u8),
}

impl MeshPrimitiveTopology {
    fn decode(value: u8) -> Self {
        match value {
            1 => MeshPrimitiveTopology::Line,
            2 => MeshPrimitiveTopology::Triangle,
            other => MeshPrimitiveTopology::Unknown(other),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct MeshRuntimeInfo {
    pub num_threads: [u32; 3],
    pub max_vertices: u32,
    pub max_primitives: u32,
    pub payload_bytes: u32,
    pub group_shared_bytes: u32,
    pub topology: MeshPrimitiveTopology,
    pub output_vectors: u32,
    pub primitive_vectors: u32,
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32> {
    let end = offset
        .checked_add(4)
        .ok_or(Error::DxilMalformed("PSV0 runtime info is truncated"))?;
    let bytes = data
        .get(offset..end)
        .ok_or(Error::DxilMalformed("PSV0 runtime info is truncated"))?;
    Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
}

pub fn mesh_runtime_info(chunk: &[u8]) -> Result<Option<MeshRuntimeInfo>> {
    if chunk.len() < 8 {
        return Err(Error::DxilMalformed("PSV0 chunk is truncated"));
    }
    let runtime_size = u32_at(chunk, 0)? as usize;
    if runtime_size < 32 || chunk.len() < 4 + runtime_size {
        return Err(Error::DxilMalformed(
            "PSV0 runtime info size is inconsistent",
        ));
    }
    let base = &chunk[4..4 + runtime_size];
    let shader_stage = base[20];
    if shader_stage != SHADER_KIND_MESH {
        return Ok(None);
    }
    let payload_bytes = u32_at(base, 8)?;
    let max_vertices = u32::from(u16::from_le_bytes([base[12], base[13]]));
    let max_primitives = u32::from(u16::from_le_bytes([base[14], base[15]]));
    if max_vertices == 0 || max_primitives == 0 {
        return Err(Error::DxilMalformed(
            "PSV0 mesh shader declares zero output capacity",
        ));
    }
    let num_threads = if runtime_size >= 48 {
        [u32_at(base, 36)?, u32_at(base, 40)?, u32_at(base, 44)?]
    } else {
        [0, 0, 0]
    };
    Ok(Some(MeshRuntimeInfo {
        num_threads,
        max_vertices,
        max_primitives,
        payload_bytes,
        group_shared_bytes: u32_at(base, 0)?,
        topology: MeshPrimitiveTopology::decode(base[23]),
        output_vectors: u32::from(base[32]),
        primitive_vectors: u32::from(base[22]),
    }))
}
